//! One folder per utterance: its recording, its words and its current state.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use gruve_events::{Began, Ending, Envelope, Event, Rest, SegId, Stage, UttId};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::files;
use crate::recording::{self, Recording};

const RECORDING: &str = "audio.wav";
const ORDER: &str = "order.json";
const HEARD: &str = "heard.jsonl";

/// What is known about an utterance, as `order.json` holds it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Order {
    pub utt: UttId,
    pub began: Began,
    /// It is meant for the assistant, so it belongs on disk.
    pub for_us: bool,
    pub ending: Option<Ending>,
    pub stage: Stage,
    /// Empty while it is still on its way.
    pub rest: Option<Rest>,
    /// What was heard, by segment.
    pub segments: BTreeMap<SegId, String>,
    /// The text of the whole recording, recognised in one pass. It can arrive too late to be
    /// used; what was really sent is up to the conversation machine.
    pub whole: Option<String>,
    /// The same for the cleaned text.
    pub cleaned: Option<String>,
    /// The words of an order that was typed instead of spoken.
    pub typed: Option<String>,
    /// How many samples of the recording are from before the position with which it began.
    #[serde(default)]
    pub earlier_samples: u64,
    pub began_at: Timestamp,
    pub changed_at: Timestamp,
}

struct Folder {
    path: PathBuf,
    on_disk: bool,
    order: Order,
    heard: Option<File>,
    recording: Option<Recording>,
    /// The newest event about its speech. Answers to earlier questions miss that speech.
    last_speech: u64,
}

pub struct Folders {
    disk: PathBuf,
    memory: PathBuf,
    open: BTreeMap<UttId, Folder>,
    owners: BTreeMap<SegId, UttId>,
    /// The newest typed text, until its utterance begins.
    typed: Option<Envelope>,
}

impl Folders {
    pub fn open(disk: &Path, memory: &Path) -> io::Result<Folders> {
        files::make_folder(disk)?;
        files::make_folder(memory)?;

        let mut open = BTreeMap::new();
        // Disk comes last: the finished copy there wins over what a move left in memory.
        for (place, on_disk) in [(memory, false), (disk, true)] {
            for entry in fs::read_dir(place)? {
                let path = entry?.path();
                let Ok(content) = fs::read(path.join(ORDER)) else {
                    continue;
                };
                let Ok(order) = serde_json::from_slice::<Order>(&content) else {
                    continue;
                };
                let folder = Folder {
                    path,
                    on_disk,
                    order,
                    heard: None,
                    recording: None,
                    last_speech: 0,
                };
                open.insert(folder.order.utt, folder);
            }
        }
        let mut folders = Folders {
            disk: disk.to_owned(),
            memory: memory.to_owned(),
            open,
            owners: BTreeMap::new(),
            typed: None,
        };
        // On a full disk they stay in memory for now, and `tidy` tries again.
        let _ = folders.finish_moves();
        folders.forget_undecided()?;
        Ok(folders)
    }

    /// Moves what is meant for the assistant to disk, if that did not work before.
    pub fn finish_moves(&mut self) -> io::Result<()> {
        let waiting: Vec<UttId> = self
            .open
            .values()
            .filter(|folder| folder.order.for_us && !folder.on_disk)
            .map(|folder| folder.order.utt)
            .collect();
        // One that cannot move must not hold up the others.
        let mut result = Ok(());
        for utt in waiting {
            result = result.and(self.keep(utt));
        }
        result
    }

    fn forget_undecided(&mut self) -> io::Result<()> {
        self.open
            .retain(|_, folder| folder.on_disk || folder.order.for_us);
        for entry in fs::read_dir(&self.memory)? {
            let path = entry?.path();
            if !self.open.values().any(|folder| folder.path == path) {
                fs::remove_dir_all(path)?;
            }
        }
        Ok(())
    }

    fn place_on_disk(&self, order: &Order) -> PathBuf {
        let day = order
            .began_at
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .date();
        self.disk.join(format!("{day}-{}", order.utt.0))
    }

    /// Keeps `order.json` true to what just happened.
    pub fn follow(&mut self, envelope: &Envelope) -> io::Result<()> {
        let event = &envelope.event;
        if let Event::Typed { .. } | Event::Addressed { .. } = event {
            self.typed = Some(envelope.clone());
            return Ok(());
        }
        if let Event::UttBegan { utt, began, .. } = event {
            let is_its_text =
                |typed: &&Envelope| began.has_transcript() && envelope.cause == Some(typed.seq);
            let typed = self.typed.as_ref().filter(is_its_text).cloned();
            self.begin(*utt, *began, envelope, typed.as_ref())?;
            // Only now, so that trying again after an error still has the text.
            self.typed.take_if(|_| typed.is_some());
            return Ok(());
        }
        let utt = match event {
            Event::UttText { utt, .. }
            | Event::UttEnded { utt, .. }
            | Event::UttReopened { utt }
            | Event::UttStage { utt, .. }
            | Event::UttRest { utt, .. }
            | Event::TextWhole { utt, .. }
            | Event::Shaped { utt, .. } => utt,
            _ => return Ok(()),
        };
        let Some(folder) = self.open.get_mut(utt) else {
            return Ok(());
        };

        let is_outdated = envelope
            .cause
            .is_some_and(|asked| asked < folder.last_speech);
        let order = &mut folder.order;
        match event {
            Event::TextWhole { .. } | Event::Shaped { .. } if is_outdated => return Ok(()),
            Event::UttText { seg, text, .. } => {
                order.segments.insert(*seg, text.clone());
            }
            Event::UttEnded { ending, .. } => {
                order.ending = Some(ending.clone());
                if let Some(recording) = &mut folder.recording {
                    recording.write_down()?;
                }
            }
            Event::UttReopened { .. } => {
                order.ending = None;
                order.stage = Stage::Collecting;
                order.whole = None;
                order.cleaned = None;
                folder.last_speech = envelope.seq;
            }
            Event::UttStage { stage, .. } => {
                order.stage = *stage;
                order.rest = None;
            }
            Event::UttRest { rest, .. } => {
                order.rest = Some(*rest);
                if let Some(recording) = &mut folder.recording {
                    recording.write_down()?;
                }
                // It can rest for days, so close its files. They open again when needed.
                folder.recording = None;
                folder.heard = None;
            }
            Event::TextWhole { text, .. } => order.whole = Some(text.clone()),
            Event::Shaped { text, .. } => order.cleaned = Some(text.clone()),
            _ => {}
        }
        folder.save()
    }

    fn begin(
        &mut self,
        utt: UttId,
        began: Began,
        beginning: &Envelope,
        typed: Option<&Envelope>,
    ) -> io::Result<()> {
        // It can turn from speech in a window into a called or a released order.
        if let Some(folder) = self.open.get_mut(&utt) {
            folder.order.began = began;
            return folder.save();
        }
        let now = Timestamp::now();
        let path = self.memory.join(utt.0.to_string());
        files::make_folder(&path)?;
        // Before order.json, without which the folder does not count. The text and the beginning
        // are therefore both there after a crash, or neither.
        if let Some(typed) = typed {
            let mut heard = files::open_for_append(&path.join(HEARD))?;
            files::append_line(&mut heard, typed)?;
            files::append_line(&mut heard, beginning)?;
        }
        let order = Order {
            utt,
            began,
            // An explicit address or a typed order counts immediately, even across a crash.
            for_us: typed.is_some(),
            ending: None,
            stage: Stage::Collecting,
            rest: None,
            segments: BTreeMap::new(),
            whole: typed.and_then(|given| match &given.event {
                Event::Addressed { text, .. } => Some(text.clone()),
                _ => None,
            }),
            cleaned: None,
            typed: typed.and_then(|typed| match &typed.event {
                Event::Typed { text } => Some(text.clone()),
                _ => None,
            }),
            earlier_samples: 0,
            began_at: now,
            changed_at: now,
        };
        let mut folder = Folder {
            path,
            on_disk: false,
            order,
            heard: None,
            recording: None,
            last_speech: 0,
        };
        folder.save()?;
        self.open.insert(utt, folder);
        Ok(())
    }

    pub fn attach(&mut self, seg: SegId, utt: UttId) -> io::Result<()> {
        if !self.open.contains_key(&utt) {
            return Err(io::ErrorKind::NotFound.into());
        }
        self.owners.insert(seg, utt);
        Ok(())
    }

    pub fn detach(&mut self, seg: SegId) {
        self.owners.remove(&seg);
    }

    pub fn owner_of(&self, seg: SegId) -> Option<UttId> {
        self.owners.get(&seg).copied()
    }

    pub fn write_heard(&mut self, utt: UttId, envelope: &Envelope) -> io::Result<()> {
        let Some(folder) = self.open.get_mut(&utt) else {
            return Ok(());
        };
        // First, so that trying again after an error does not write the line twice.
        if let Event::SpeechStart { .. } | Event::SpeechEnd { .. } = envelope.event {
            folder.last_speech = folder.last_speech.max(envelope.seq);
            folder.order.whole = None;
            folder.order.cleaned = None;
            folder.save()?;
        }
        if folder.heard.is_none() {
            let path = folder.path.join(HEARD);
            let mut file = files::open_for_append(&path)?;
            files::close_torn_line(&mut file)?;
            folder.heard = Some(file);
        }
        files::append_line(folder.heard.as_mut().expect("opened above"), envelope)?;
        if folder.order.rest.is_some() {
            folder.heard = None;
        }
        Ok(())
    }

    pub fn record(&mut self, utt: UttId, samples: &[i16]) -> io::Result<()> {
        let Some(folder) = self.open.get_mut(&utt) else {
            return Ok(());
        };
        if folder.recording.is_none() {
            folder.recording = Some(Recording::open(&folder.path.join(RECORDING))?);
        }
        folder
            .recording
            .as_mut()
            .expect("opened above")
            .add(samples)
    }

    pub fn record_before(&mut self, utt: UttId, samples: &[i16]) -> io::Result<()> {
        // An empty recording, if nothing was recorded so far.
        self.record(utt, &[])?;
        let Some(path) = self.recording(utt)? else {
            return Ok(());
        };
        recording::put_before(&path, samples)?;
        // What was open is the file from before.
        let Some(folder) = self.open.get_mut(&utt) else {
            return Ok(());
        };
        folder.recording = None;
        folder.order.earlier_samples += samples.len() as u64;
        folder.save()
    }

    /// The recording's path, once every sample so far is in the file.
    pub fn recording(&mut self, utt: UttId) -> io::Result<Option<PathBuf>> {
        let Some(folder) = self.open.get_mut(&utt) else {
            return Ok(None);
        };
        let path = folder.path.join(RECORDING);
        match &mut folder.recording {
            Some(recording) => recording.write_down()?,
            // Opening it corrects the length, if a crash came before that was written.
            None if path.exists() => drop(Recording::open(&path)?),
            None => return Ok(None),
        }
        Ok(Some(path))
    }

    /// Moves the folder from memory to disk.
    pub fn keep(&mut self, utt: UttId) -> io::Result<()> {
        let Some(folder) = self.open.get(&utt) else {
            return Err(io::ErrorKind::NotFound.into());
        };
        if folder.on_disk {
            return Ok(());
        }
        let kept = self.place_on_disk(&folder.order);
        let folder = self.open.get_mut(&utt).expect("found above");

        // Written down first, so that a later start knows it even if the copy fails.
        // It is not a change of the order, so trying again does not make it look newer.
        folder.order.for_us = true;
        folder.write_order()?;
        if let Some(recording) = &mut folder.recording {
            recording.write_down()?;
        }
        if let Err(why) = copy(&folder.path, &kept) {
            // It goes on in memory, and nothing half finished stays behind.
            let _ = fs::remove_dir_all(&kept);
            return Err(why);
        }
        let in_memory = std::mem::replace(&mut folder.path, kept);
        folder.on_disk = true;
        folder.heard = None;
        folder.recording = None;
        fs::remove_dir_all(in_memory)
    }

    pub fn forget(&mut self, utt: UttId) -> io::Result<()> {
        self.owners.retain(|_, owner| *owner != utt);
        match self.open.remove(&utt) {
            Some(folder) => fs::remove_dir_all(folder.path),
            None => Ok(()),
        }
    }

    pub fn read_heard(&self) -> io::Result<Vec<(UttId, Envelope)>> {
        let mut heard = Vec::new();
        for (utt, folder) in &self.open {
            match files::read_lines(&folder.path.join(HEARD)) {
                Ok(envelopes) => heard.extend(envelopes.into_iter().map(|heard| (*utt, heard))),
                Err(why) if why.kind() == io::ErrorKind::NotFound => {}
                Err(why) => return Err(why),
            }
        }
        Ok(heard)
    }

    pub fn path_on_disk(&self, utt: UttId) -> Option<&Path> {
        let folder = self.open.get(&utt).filter(|folder| folder.on_disk)?;
        Some(&folder.path)
    }

    pub fn orders(&self) -> impl Iterator<Item = &Order> {
        self.open.values().map(|folder| &folder.order)
    }

    pub fn order(&self, utt: UttId) -> Option<&Order> {
        self.open.get(&utt).map(|folder| &folder.order)
    }

    /// Every utterance, oldest first, with its size.
    pub fn with_sizes(&self) -> io::Result<Vec<(&Order, u64)>> {
        let mut orders = Vec::new();
        for folder in self.open.values() {
            orders.push((&folder.order, size_of(&folder.path)?));
        }
        orders.sort_by_key(|(order, _)| order.began_at);
        Ok(orders)
    }
}

impl Folder {
    fn save(&mut self) -> io::Result<()> {
        self.order.changed_at = Timestamp::now();
        self.write_order()
    }

    fn write_order(&self) -> io::Result<()> {
        files::replace(
            &self.path.join(ORDER),
            &serde_json::to_vec_pretty(&self.order)?,
        )
    }
}

/// order.json goes last. Without it the copy does not count.
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    files::make_folder(to)?;
    for name in [RECORDING, HEARD, ORDER] {
        match fs::read(from.join(name)) {
            Ok(content) => files::replace(&to.join(name), &content)?,
            Err(why) if why.kind() == io::ErrorKind::NotFound => {}
            Err(why) => return Err(why),
        }
    }
    Ok(())
}

fn size_of(folder: &Path) -> io::Result<u64> {
    let mut bytes = 0;
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let about = entry.metadata()?;
        bytes += if about.is_dir() {
            size_of(&entry.path())?
        } else {
            about.len()
        };
    }
    Ok(bytes)
}
