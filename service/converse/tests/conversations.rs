//! Leaving a conversation and coming back to it, against a scripted NeoPi that keeps session
//! files.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::neopi::Act::{Report, Stall};
use common::neopi::{Reply, Script, Shared, launcher_with_sessions};
use common::{World, prepare, run};
use gruve_converse::{Change, Conversations, Listed};
use gruve_events::{Command, Event};
use gruve_neopi::Conversation as Sessions;
use tokio::time::sleep;

struct Scene {
    world: World,
    script: Shared,
}

fn answer() -> Reply {
    Reply::Turn(vec![Report("yes", "Done.")])
}

async fn play(replies: impl IntoIterator<Item = Reply>) -> Scene {
    let folder = tempfile::tempdir().unwrap();
    // The journal and the sessions share a folder, as in a profile.
    let state = folder.path().join("state");
    let sessions = Sessions::in_folder(state.join("session")).unwrap();
    let script = Shared::default();
    script.lock().unwrap().replies = replies.into_iter().collect();
    script.lock().unwrap().sessions = Some(state.join("session"));
    let launcher = launcher_with_sessions(script.clone(), sessions.clone());
    let (mut conversation, handle) = prepare(&folder, launcher);
    conversation.keep_conversations(Conversations::read(&state), sessions);
    let world = run(folder, conversation, handle).await;
    Scene { world, script }
}

impl Scene {
    async fn order(&mut self, text: &str) {
        self.world.type_in(text).await;
        self.world.settle().await;
    }

    async fn list(&self) -> Vec<Listed> {
        self.world.handle.list_conversations().await.unwrap()
    }

    async fn change(&self, change: Change) -> Result<String, String> {
        let result = self.world.handle.change_conversation(change).await;
        result
            .unwrap()
            .map(|answer| answer["text"].as_str().unwrap().to_owned())
    }

    fn read<T>(&self, look: impl Fn(&Script) -> T) -> T {
        look(&self.script.lock().unwrap())
    }

    fn session(&self) -> PathBuf {
        self.read(|script| script.session.clone().unwrap())
    }
}

fn open(which: &str, after_turn: bool) -> Change {
    Change::Open {
        which: which.to_owned(),
        after_turn,
    }
}

fn titles(list: &[Listed]) -> Vec<(&str, bool)> {
    list.iter().map(|it| (it.title.as_str(), it.open)).collect()
}

#[tokio::test(start_paused = true)]
async fn an_older_conversation_is_opened_again_and_goes_on_in_its_own_session() {
    let mut scene = play([answer(), answer(), answer()]).await;
    scene.order("Where is the tax form?").await;
    let first = scene.session();
    let list = scene.list().await;
    assert_eq!(titles(&list), [("Where is the tax form?", true)]);
    assert!(list[0].number_one.as_ref().unwrap().file == first);

    let said = scene.change(Change::New { after_turn: false }).await;
    assert_eq!(said.as_deref(), Ok("A new conversation is open."));
    scene.order("What is the weather?").await;
    assert_eq!(scene.read(|script| script.fresh_conversations), 1);
    let list = scene.list().await;
    assert_eq!(
        titles(&list),
        [
            ("What is the weather?", true),
            ("Where is the tax form?", false)
        ]
    );

    let already = scene.change(open("weather", false)).await;
    assert_eq!(
        already,
        Err("That conversation is already open.".to_owned())
    );
    let said = scene.change(open("tax form", false)).await;
    assert_eq!(said.as_deref(), Ok("“Where is the tax form?” is open."));
    scene.order("And the deadline?").await;
    assert_eq!(scene.read(|script| script.opened.clone()), [first.clone()]);
    assert_eq!(scene.read(|script| script.fresh_conversations), 1);
    assert_eq!(scene.session(), first);
    assert_eq!(
        titles(&scene.list().await),
        [
            ("Where is the tax form?", true),
            ("What is the weather?", false)
        ]
    );
    let status = scene.world.handle.ask_status().await.unwrap();
    assert_eq!(status.conversation.unwrap().title, "Where is the tax form?");
}

#[tokio::test(start_paused = true)]
async fn nothing_is_left_while_an_order_is_under_way_unless_the_change_may_wait() {
    let mut scene = play([answer(), answer(), Reply::Turn(vec![Stall]), answer()]).await;
    scene.order("Where is the tax form?").await;
    let first = scene.session();
    scene
        .change(Change::New { after_turn: false })
        .await
        .unwrap();
    scene.order("What is the weather?").await;

    scene.world.type_in("Think about it.").await;
    while scene.read(|script| script.prompts.len()) < 3 {
        sleep(Duration::from_millis(10)).await;
    }
    let refused = scene.change(open("tax", false)).await.unwrap_err();
    assert!(refused.contains("still working"), "{refused}");
    let waits = scene.change(open("tax", true)).await.unwrap();
    assert!(
        waits.contains("opens as soon as nothing is under way"),
        "{waits}"
    );
    sleep(Duration::from_secs(20)).await;
    assert_eq!(scene.read(|script| script.opened.len()), 0);

    // "Stop" ends the turn, and with it the change that waited for its end.
    let command = Command::Stop;
    scene.world.tell(Event::User { command }).await;
    scene.world.settle().await;
    assert_eq!(scene.read(|script| script.opened.len()), 0);
    let stay = scene.change(Change::Stay).await;
    assert_eq!(stay.as_deref(), Ok("No change was waiting."));

    // Asked again during a turn that ends by itself, it opens right after that turn.
    scene.world.type_in("Is it raining?").await;
    while scene.read(|script| script.prompts.len()) < 4 {
        sleep(Duration::from_millis(10)).await;
    }
    scene.change(open("tax", true)).await.unwrap();
    scene.world.settle().await;
    assert_eq!(scene.read(|script| script.opened.clone()), [first]);
    assert!(scene.list().await[0].title.contains("tax form"));
}

#[tokio::test(start_paused = true)]
async fn a_conversation_that_another_neopi_holds_leaves_her_where_she_was() {
    let mut scene = play([answer(), answer(), answer()]).await;
    scene.order("Where is the tax form?").await;
    scene
        .change(Change::New { after_turn: false })
        .await
        .unwrap();
    scene.order("What is the weather?").await;
    let second = scene.session();

    scene.script.lock().unwrap().held = true;
    scene.change(open("tax", false)).await.unwrap();
    let events = scene.world.settle().await;
    let is_told = |event: &Event| matches!(event, Event::Notice { text, .. } if text.contains("open in another NeoPi"));
    assert!(events.iter().any(|it| is_told(&it.event)), "{events:?}");
    assert_eq!(scene.session(), second);
    let list = scene.list().await;
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].title, "What is the weather?");
    assert!(list[0].open);

    // The next order still goes to the conversation she is in.
    scene.order("And tomorrow?").await;
    assert_eq!(scene.read(|script| script.fresh_conversations), 1);
    assert_eq!(scene.session(), second);
}

#[tokio::test(start_paused = true)]
async fn a_spoken_fresh_conversation_is_listed_like_any_other() {
    let mut scene = play([answer(), answer()]).await;
    scene.order("Where is the tax form?").await;
    scene
        .order("Fresh conversation. What is the weather?")
        .await;
    let list = scene.list().await;
    assert_eq!(
        titles(&list),
        [
            ("What is the weather?", true),
            ("Where is the tax form?", false)
        ]
    );
    let renamed = scene
        .change(Change::Rename {
            which: "weather".to_owned(),
            title: "Rain".to_owned(),
        })
        .await;
    let id = list[0].id;
    assert_eq!(
        renamed,
        Ok(format!("Conversation {id} is called “Rain” now."))
    );
    assert!(scene.list().await[0].named);
}
