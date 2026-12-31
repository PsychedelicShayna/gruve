//! `gruve-overlay play <file>`: shows a stream in a window above everything. `-` is the input
//! from another program.

mod session;

use std::{
    error::Error,
    fs::File,
    io::{self, BufReader, Read, Write},
    ops::RangeInclusive,
    process::ExitCode,
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use gruve_events::{Event as SpeechEvent, Line, SegId};
use gruve_overlay::{
    Accent, Draft, Editor, Frame, StreamClock, Surface, View, X11Window, follow, follow_edits,
    frame, load_font,
};
use x11rb::{
    connection::{Connection, RequestConnection},
    protocol::Event,
    rust_connection::RustConnection,
};

const USAGE: &str = "usage: gruve-overlay play|edit <stream.jsonl or -> [--font <family>] [--size <pixels>] [--receipts (edit only)]";

/// On a narrow monitor, or with big letters, there are fewer.
const MOST_COLUMNS: usize = 64;
const DEFAULT_FONT: &str = "monospace";
const DEFAULT_SIZE: f32 = 21.0;
const SIZES: RangeInclusive<f32> = 6.0..=100.0;
const FRAME: Duration = Duration::from_micros(16_667);
/// A recording can end in the middle of something. The picture may finish for this long.
const FINISHES: Duration = Duration::from_secs(3);

type Failure = Box<dyn Error + Send + Sync>;

struct Options {
    edit: bool,
    receipts: bool,
    stream: String,
    font: String,
    size: f32,
}

/// What the program waits for.
enum Happening {
    Stream(Line, StreamClock),
    Draft(Draft, StreamClock, Sender<()>),
    StreamEnded(Result<(), Failure>),
    Screen(Event),
    Locked(bool),
    ScreenGone(Failure),
}

fn read_options(mut words: impl Iterator<Item = String>) -> Option<Options> {
    let edit = match words.next()?.as_str() {
        "play" => false,
        "edit" => true,
        _ => return None,
    };
    let mut options = Options {
        edit,
        receipts: false,
        stream: words.next()?,
        font: DEFAULT_FONT.to_owned(),
        size: DEFAULT_SIZE,
    };

    while let Some(name) = words.next() {
        if edit && name == "--receipts" {
            options.receipts = true;
            continue;
        }
        let value = words.next()?;
        match name.as_str() {
            "--font" => options.font = value,
            "--size" => options.size = value.parse().ok().filter(|size| SIZES.contains(size))?,
            _ => return None,
        }
    }
    Some(options)
}

fn follow_stream(path: &str, edit: bool, happenings: Sender<Happening>) -> Result<(), Failure> {
    let source: Box<dyn Read + Send> = match path {
        "-" => Box::new(io::stdin()),
        path => Box::new(File::open(path)?),
    };
    let source = BufReader::new(source);

    thread::spawn(move || {
        let result = if edit {
            follow_edits(source, |draft, clock| {
                // Only one full page can wait in the screen queue.
                let (received, ready) = channel();
                happenings
                    .send(Happening::Draft(draft, clock, received))
                    .is_ok()
                    && ready.recv().is_ok()
            })
            .map_err(Failure::from)
        } else {
            follow(source, |line, clock| {
                happenings.send(Happening::Stream(line, clock)).is_ok()
            })
            .map_err(Failure::from)
        };
        let _ = happenings.send(Happening::StreamEnded(result));
    });
    Ok(())
}

fn follow_screen(connection: Arc<RustConnection>, happenings: Sender<Happening>) {
    thread::spawn(move || {
        loop {
            let happening = match connection.wait_for_event() {
                Ok(event) => Happening::Screen(event),
                Err(error) => Happening::ScreenGone(error.into()),
            };
            let is_over = matches!(happening, Happening::ScreenGone(_));
            if happenings.send(happening).is_err() || is_over {
                break;
            }
        }
    });
}

/// Waits for the next happening, but not longer than until `due`.
fn wait(happenings: &Receiver<Happening>, due: Option<Instant>) -> Option<Happening> {
    let Some(due) = due else {
        return happenings.recv().ok();
    };

    let left = due.saturating_duration_since(Instant::now());
    happenings.recv_timeout(left).ok()
}

/// When to draw next.
struct Schedule {
    due: Option<Instant>,
    /// Two pictures are at least one frame apart.
    earliest: Instant,
}

impl Schedule {
    fn new(now: Instant) -> Schedule {
        Schedule {
            due: None,
            earliest: now,
        }
    }

    /// Something new has happened, so whatever was planned for later does not count any more.
    fn draw_soon(&mut self) {
        self.due = Some(self.earliest);
    }

    /// The picture of `now` is shown, and stays valid for `valid`.
    fn has_drawn(&mut self, now: Instant, valid: Option<Duration>) {
        self.earliest = now + FRAME;
        self.due = valid.map(|valid| self.earliest.max(now + valid));
    }

    fn is_due(&self) -> bool {
        self.due.is_some_and(|due| due <= Instant::now())
    }
}

/// Everything that is shown, and what it is shown on.
struct Show<S: Surface> {
    editor: Option<Editor>,
    view: View,
    surface: S,
    /// There is no time before the first line of the stream.
    clock: Option<StreamClock>,
    /// Chooses the unknown letters.
    seed: u64,
    shown: Option<Frame>,
    lines_shown: u32,
    monitor: Option<String>,
}

impl<S: Surface> Show<S> {
    fn forget(&mut self, columns: usize) -> Result<(), Failure> {
        self.surface.hide()?;
        self.editor = None; // Every later update may contain pre-lock words.
        let available = self.view.preview_width();
        self.view = View::new(columns);
        self.view.set_preview_width(available);
        self.monitor = None;
        self.shown = None;
        self.clock = None;
        Ok(())
    }

    /// Draws the present moment, and returns how long that picture is valid.
    fn draw(&mut self) -> Result<Option<Duration>, Failure> {
        match self.clock {
            Some(clock) => self.draw_at(clock.now_ms()),
            None => Ok(None),
        }
    }

    fn draw_at(&mut self, now: u64) -> Result<Option<Duration>, Failure> {
        self.view.pass_time(now);
        let frame = match &self.editor {
            Some(editor) => editor.frame(now, self.seed),
            None => frame(&self.view, now, self.seed),
        };

        if frame.panel.opacity <= 0.0 {
            self.surface.hide()?;
            self.shown = None;
        } else {
            let is_new = self.shown.is_none()
                || self.lines_shown != self.view.lines_begun()
                || self.monitor.as_deref() != self.view.monitor();
            if is_new {
                self.lines_shown = self.view.lines_begun();
                self.monitor = self.view.monitor().map(str::to_owned);
                self.surface.place_on(self.monitor.as_deref())?;
            }
            if is_new || self.shown.as_ref() != Some(&frame) {
                self.surface.draw(&frame)?;
                self.shown = Some(frame);
            }
        }

        let next = match &self.editor {
            Some(editor) => editor.next_change(now),
            None => self.view.next_change(now),
        };
        Ok(next.map(|ms| Duration::from_millis(ms - now)))
    }
}

/// After a lock, a snapshot can replay an entire private conversation. Only
/// accept live pieces starting with the first new speech.start. Segment numbers
/// increase across dictations, including when a correction arrives late.
#[derive(Default)]
struct Privacy {
    interrupted: bool,
    first_public: Option<SegId>,
    first_sample: Option<u64>,
}

impl Privacy {
    fn interrupt(&mut self) {
        self.interrupted = true;
        self.first_public = None;
        self.first_sample = None;
    }

    fn accepts(&mut self, line: &Line) -> bool {
        if !self.interrupted {
            return true;
        }
        let Line::Event(envelope) = line else {
            return false;
        };
        match envelope.event {
            SpeechEvent::SpeechStart { seg, sample }
            | SpeechEvent::WakeHeard {
                seg, onset: sample, ..
            } => {
                self.first_public.get_or_insert(seg);
                self.first_sample.get_or_insert(sample);
                true
            }
            SpeechEvent::OrderDraft { from, .. } | SpeechEvent::Addressed { from, .. } => {
                self.first_sample.is_some_and(|first| from >= first)
            }
            SpeechEvent::Shaped { .. } => self.first_public.is_some(),
            SpeechEvent::SpeechLevel { seg, .. }
            | SpeechEvent::SpeechEnd { seg, .. }
            | SpeechEvent::TextSegment { seg, .. }
            | SpeechEvent::TextFailed { seg, .. } => {
                self.first_public.is_some_and(|first| seg >= first)
            }
            _ => true,
        }
    }
}

fn run(options: &Options) -> Result<(), Failure> {
    let font = load_font(&options.font)?;
    let (connection, screen) = x11rb::connect(None)?;
    let connection = Arc::new(connection);
    connection.prefetch_maximum_request_bytes();

    let since_1970 = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let surface = X11Window::open(connection.clone(), screen, font, options.size)?;
    let available = surface.count_columns()?;
    let columns = available.min(MOST_COLUMNS);
    let mut show = Show {
        editor: options.edit.then(|| Editor::new(available)),
        view: View::new(columns),
        surface,
        clock: None,
        seed: since_1970.as_secs(),
        shown: None,
        lines_shown: 0,
        monitor: None,
    };
    show.view.set_preview_width(available);

    let (sender, happenings) = channel();
    let mut locked = session::watch(sender.clone());
    let mut covered = show.surface.has_screen_cover()?;
    let mut privacy = Privacy::default();
    if covered || locked == Some(true) {
        privacy.interrupt();
    }
    follow_stream(&options.stream, options.edit, sender.clone())?;
    follow_screen(connection, sender);
    let mut schedule = Schedule::new(Instant::now());
    let mut ends: Option<Instant> = None;
    let mut page = 0u64;
    let mut sent = 0u64;

    loop {
        if options.receipts && privacy.interrupted {
            // EOF disables references to a highlight for this entire take.
            return show.surface.hide();
        }
        if ends.is_some_and(|ends| schedule.due.is_none() || ends <= Instant::now()) {
            return show.surface.hide();
        }
        let raise = locked.and_then(|_| show.surface.next_raise());
        let due = schedule.due.into_iter().chain(raise).chain(ends).min();

        let first = wait(&happenings, due);
        for happening in first.into_iter().chain(happenings.try_iter()) {
            match happening {
                Happening::Draft(update, clock, received) => {
                    if !privacy.interrupted
                        && !covered
                        && locked != Some(true)
                        && let Some(editor) = &mut show.editor
                    {
                        editor.update(update, clock.now_ms());
                        page += 1;
                        show.clock = Some(clock);
                        schedule.draw_soon();
                    }
                    let _ = received.send(());
                }
                Happening::Stream(line, clock) => {
                    if covered || locked == Some(true) {
                        continue;
                    }
                    if !privacy.accepts(&line) {
                        // A snapshot replaces state after a gap. Even if we cannot
                        // replay its contents, the old picture is no longer valid.
                        if matches!(line, Line::Snapshot { .. }) {
                            show.forget(columns)?;
                            schedule.due = None;
                        }
                        continue;
                    }
                    let now = match &line {
                        Line::Event(envelope) => envelope.mono_ms,
                        Line::Snapshot { .. } => clock.now_ms(),
                    };
                    show.view.follow(&line, now);
                    show.clock = Some(clock);
                    schedule.draw_soon();
                }
                Happening::StreamEnded(result) => {
                    result?;
                    ends = Some(Instant::now() + FINISHES);
                }
                Happening::Locked(state) => locked = Some(state),
                Happening::Screen(event) => {
                    if matches!(
                        event,
                        Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_)
                    ) {
                        show.view.set_preview_width(show.surface.count_columns()?);
                        show.shown = None;
                        schedule.draw_soon();
                    }
                    if show.surface.cover_may_have_changed(&event) {
                        covered = show.surface.has_screen_cover()?;
                    }
                    show.surface.notice(&event)?;
                }
                Happening::ScreenGone(error) => return Err(error),
            }
            if covered || locked == Some(true) {
                show.forget(columns)?;
                schedule.due = None;
                privacy.interrupt();
            }
        }

        if locked == Some(false) {
            show.surface.stay_on_top()?;
        }
        if schedule.is_due() {
            // A locker might have appeared before its MapNotify reached the queue.
            if show.shown.is_none() && show.surface.has_screen_cover()? {
                covered = true;
                show.forget(columns)?;
                schedule.due = None;
                privacy.interrupt();
                continue;
            }
            let now = Instant::now();
            let valid = show.draw()?;
            // Report only a sequence number and only after drawing an
            // actual change. An early, transparent animation frame or a
            // full pipe is no evidence of a visible highlight.
            if options.receipts
                && page != sent
                && show.shown.as_ref().is_some_and(|frame| {
                    frame.glyphs.iter().any(|g| {
                        g.accent != Accent::Speech
                            && !g.letter.is_whitespace()
                            && g.ink.opacity > 0.25
                            && g.underline > 0.
                    })
                })
            {
                writeln!(io::stdout().lock(), "{page}")?;
                sent = page;
            }
            schedule.has_drawn(now, valid);
        }
    }
}

fn main() -> ExitCode {
    let Some(options) = read_options(std::env::args().skip(1)) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };

    match run(&options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("gruve-overlay: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_words_and_snapshots_cannot_restore_private_speech() {
        let mut privacy = Privacy::default();
        privacy.interrupt();
        let snapshot = include_str!("../../../core/events/tests/examples/snapshot.jsonl");
        assert!(!privacy.accepts(&serde_json::from_str(snapshot).unwrap()));
        let mut accepts = |event: &str| {
            let line =
                format!(r#"{{"v":1,"seq":1,"mono_ms":0,"audio":0,"cause":null,"event":{event}}}"#);
            privacy.accepts(&serde_json::from_str(&line).unwrap())
        };
        let late = r#"{"type":"text.segment","seg":2,"rev":2,"text":"private","last":true,"witness":"clear"}"#;
        assert!(!accepts(late));
        assert!(!accepts(
            r#"{"type":"order.draft","from":1,"text":"private"}"#
        ));
        assert!(!accepts(
            r#"{"type":"addressed","began":{"wake":"computer"},"from":3,"text":"old"}"#
        ));
        assert!(!accepts(r#"{"type":"shaped","utt":1,"text":"old"}"#));
        assert!(accepts(r#"{"type":"speech.start","seg":3,"sample":0}"#));
        assert!(!accepts(late));
        assert!(accepts(
            r#"{"type":"text.segment","seg":3,"rev":1,"text":"fresh","last":true,"witness":"clear"}"#
        ));
    }

    #[test]
    fn an_event_does_not_wait_for_what_was_planned_before() {
        let now = Instant::now();
        let mut schedule = Schedule::new(now);

        schedule.has_drawn(now, Some(Duration::from_secs(8)));
        assert_eq!(schedule.due, Some(now + Duration::from_secs(8)));
        schedule.draw_soon();
        assert_eq!(schedule.due, Some(now + FRAME));
    }

    #[test]
    fn pictures_are_a_frame_apart() {
        let now = Instant::now();
        let mut schedule = Schedule::new(now);

        schedule.has_drawn(now, Some(Duration::ZERO));
        assert_eq!(schedule.due, Some(now + FRAME));
        schedule.has_drawn(now, None);
        assert_eq!(schedule.due, None);
        schedule.draw_soon();
        assert_eq!(schedule.due, Some(now + FRAME));
    }

    #[derive(Default)]
    struct Counter {
        followed: u32,
        drawn: u32,
    }

    impl Surface for Counter {
        fn place_on(&mut self, _: Option<&str>) -> Result<(), Failure> {
            self.followed += 1;
            Ok(())
        }

        fn draw(&mut self, _: &Frame) -> Result<(), Failure> {
            self.drawn += 1;
            Ok(())
        }

        fn hide(&mut self) -> Result<(), Failure> {
            Ok(())
        }
    }

    #[test]
    fn a_new_line_rechecks_primary_even_if_it_looks_the_same() {
        let mut show = Show {
            editor: None,
            view: View::new(MOST_COLUMNS),
            surface: Counter::default(),
            clock: None,
            seed: 0,
            shown: None,
            lines_shown: 0,
            monitor: None,
        };
        let mut happens = |mono_ms: u64, event: &str| {
            let line = format!(
                r#"{{"v":1,"seq":1,"mono_ms":{mono_ms},"audio":0,"cause":null,"event":{event}}}"#
            );
            follow(line.as_bytes(), |line, _| {
                show.view.follow(&line, mono_ms);
                true
            })
            .expect("the event is valid");
            // Much later, when everything stands still.
            show.draw_at(mono_ms + 5000).expect("nothing can fail");
            (show.surface.followed, show.surface.drawn)
        };

        let ask = r#"{"type":"desk.ask","ask":1,"worker":null,"what":"open it","serious":true}"#;
        let began = r#"{"type":"utt.began","utt":1,"began":"key","from":0}"#;
        assert_eq!(happens(1000, ask), (1, 1));
        assert_eq!(happens(10_000, r#"{"type":"agent.alive"}"#), (1, 1));
        assert_eq!(happens(20_000, began), (2, 2));
    }
}
