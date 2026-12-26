//! Follows PipeWire's playback streams, to tell whether this computer plays sound.
//!
//! A stream counts while PipeWire runs it, which it does not do while the program has paused it.
//! Nobody listens to what it plays, so a program that plays pure silence counts too.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::CStr;
use std::io;
use std::rc::Rc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use gruve_events::Event;
use pipewire as pw;
use pw::context::ContextRc;
use pw::core::CoreRc;
use pw::loop_::{LoopRc, Timeout};
use pw::node::{Node, NodeChangeMask, NodeInfoRef, NodeListener};
use pw::registry::{GlobalObject, Registry, RegistryRc};
use pw::spa::utils::dict::DictRef;
use pw::types::ObjectType;

use crate::steady::Steady;

/// The class of every stream that a program plays.
const PLAYBACK_STREAM: &CStr = c"Stream/Output/Audio";
/// The node name of GRUVE's only stream, which `sound/` opens for cues and speech.
const OWN_STREAM: &CStr = c"gruve-sound";
/// How long to wait before looking for a PipeWire that is not there.
const RETRY: Duration = Duration::from_secs(1);

struct Quit;

pub struct Playback {
    quit: pw::channel::Sender<Quit>,
    thread: Option<JoinHandle<()>>,
}

struct PlaybackStream {
    is_running: Rc<Cell<bool>>,
    // The listener must go before its node.
    _listener: NodeListener,
    _node: Node,
}

type Streams = Rc<RefCell<HashMap<u32, PlaybackStream>>>;

/// Everything here belongs to one connection, and goes in this order.
struct Connection {
    is_lost: Rc<Cell<bool>>,
    streams: Streams,
    _registry_listener: pw::registry::Listener,
    _registry: RegistryRc,
    _core_listener: pw::core::Listener,
    _core: CoreRc,
}

/// Looks at no other value than this one, because another may be a title.
fn find_property<'a>(properties: &'a DictRef, name: &CStr) -> Option<&'a CStr> {
    // SAFETY: both pointers are valid during the call, and the name ends with a zero.
    let value = unsafe { pw::spa::sys::spa_dict_lookup(properties.as_raw_ptr(), name.as_ptr()) };
    // SAFETY: it is empty or a text that ends with a zero and lives as long as the properties.
    (!value.is_null()).then(|| unsafe { CStr::from_ptr(value) })
}

fn is_from_another_program(global: &GlobalObject<&DictRef>) -> bool {
    let property = |name| global.props.and_then(|props| find_property(props, name));
    global.type_ == ObjectType::Node
        && property(c"media.class") == Some(PLAYBACK_STREAM)
        && property(c"node.name") != Some(OWN_STREAM)
}

fn has_link_group(properties: &DictRef) -> bool {
    find_property(properties, c"node.link-group").is_some()
}

fn follow_stream(
    registry: &Registry,
    global: &GlobalObject<&DictRef>,
) -> Result<PlaybackStream, pw::Error> {
    let node: Node = registry.bind(global)?;
    let is_running = Rc::new(Cell::new(false));
    let passes_on = Cell::new(false);

    let listener = node
        .add_listener_local()
        .info({
            let is_running = Rc::clone(&is_running);
            move |info: &NodeInfoRef| {
                // An equalizer or a loopback only passes on what it gets. Whatever plays into it
                // has a stream of its own, and that may be GRUVE's. The list is empty in
                // messages about something else.
                if info.change_mask().contains(NodeChangeMask::PROPS) {
                    passes_on.set(info.props().is_some_and(has_link_group));
                }
                let state = info.as_raw().state;
                let runs = state == pw::sys::pw_node_state_PW_NODE_STATE_RUNNING;
                is_running.set(runs && !passes_on.get());
            }
        })
        .register();

    Ok(PlaybackStream {
        is_running,
        _listener: listener,
        _node: node,
    })
}

impl Connection {
    fn open(context: &ContextRc) -> Result<Connection, pw::Error> {
        let core = context.connect_rc(None)?;
        let is_lost = Rc::new(Cell::new(false));
        let core_listener = core
            .add_listener_local()
            .error({
                let is_lost = Rc::clone(&is_lost);
                move |id, _, _, _| {
                    // Other numbers mean a single stream, for example one that is gone already.
                    if id == pw::core::PW_ID_CORE {
                        is_lost.set(true);
                    }
                }
            })
            .register();

        let registry = core.get_registry_rc()?;
        let streams = Streams::default();
        let registry_listener = registry
            .add_listener_local()
            .global({
                let streams = Rc::clone(&streams);
                let registry = registry.downgrade();
                move |global| {
                    let Some(registry) = registry.upgrade() else {
                        return;
                    };
                    if is_from_another_program(global)
                        && let Ok(stream) = follow_stream(&registry, global)
                    {
                        streams.borrow_mut().insert(global.id, stream);
                    }
                }
            })
            .global_remove({
                let streams = Rc::clone(&streams);
                move |id| {
                    streams.borrow_mut().remove(&id);
                }
            })
            .register();

        Ok(Connection {
            is_lost,
            streams,
            _registry_listener: registry_listener,
            _registry: registry,
            _core_listener: core_listener,
            _core: core,
        })
    }

    fn is_playing(&self) -> bool {
        let streams = self.streams.borrow();
        streams.values().any(|stream| stream.is_running.get())
    }
}

fn wait_until(next_look: Option<Instant>) -> Timeout {
    let Some(next_look) = next_look else {
        return Timeout::Infinite;
    };
    // The loop counts whole milliseconds. One more, so that it does not wake up too early.
    let left = next_look.saturating_duration_since(Instant::now());
    Timeout::Finite(left + Duration::from_millis(1))
}

/// Tells about every change until told to quit. Nothing plays any more once PipeWire is gone. As long
/// as it was never there, nobody knows, because something else can play the sound.
fn watch(quit: pw::channel::Receiver<Quit>, publish: impl Fn(Event)) -> Result<(), pw::Error> {
    pw::init();
    let main_loop = LoopRc::new(None)?;
    let context = ContextRc::new(&main_loop, None)?;
    let is_over = Rc::new(Cell::new(false));
    let _quit = quit.attach(&main_loop, {
        let is_over = Rc::clone(&is_over);
        move |Quit| is_over.set(true)
    });

    let mut steady = Steady::default();
    let mut connection: Option<Connection> = None;
    let mut next_try = Instant::now();
    let mut was_there = false;

    while !is_over.get() {
        if connection.as_ref().is_some_and(|open| open.is_lost.get()) {
            eprintln!("gruve-media: lost PipeWire");
            connection = None;
            next_try = Instant::now() + RETRY;
        }
        if connection.is_none() && Instant::now() >= next_try {
            connection = Connection::open(&context).ok();
            next_try = Instant::now() + RETRY;
        }

        was_there |= connection.is_some();
        let is_playing = connection.as_ref().is_some_and(Connection::is_playing);
        if was_there && let Some(playing) = steady.update(is_playing, Instant::now()) {
            publish(Event::PcAudio { playing });
        }

        let next_try = connection.is_none().then_some(next_try);
        let next_look = [steady.next_look(), next_try].into_iter().flatten().min();
        main_loop.iterate(wait_until(next_look));
    }
    Ok(())
}

impl Playback {
    pub fn open(publish: impl Fn(Event) + Send + 'static) -> io::Result<Playback> {
        let (quit, quit_receiver) = pw::channel::channel();
        let thread = thread::Builder::new()
            .name("pc-audio".into())
            .spawn(move || {
                if let Err(why) = watch(quit_receiver, publish) {
                    eprintln!("gruve-media: cannot tell whether sound is playing: {why}");
                }
            })?;

        Ok(Playback {
            quit,
            thread: Some(thread),
        })
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        let _ = self.quit.send(Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
