use std::cell::RefCell;

use tokio::io::{
    AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines, ReadHalf, WriteHalf, duplex,
    split,
};
use tokio::time::Instant;

use super::*;

/// Plays the part of NeoPi.
struct Script {
    commands: Lines<BufReader<ReadHalf<DuplexStream>>>,
    frames: WriteHalf<DuplexStream>,
}

impl Script {
    async fn say(&mut self, frame: Value) {
        let line = format!("{frame}\n");
        self.frames.write_all(line.as_bytes()).await.unwrap();
    }

    async fn hear(&mut self) -> Value {
        serde_json::from_str(&self.commands.next_line().await.unwrap().unwrap()).unwrap()
    }

    /// Hears a command and says that it went well.
    async fn grant(&mut self, kind: &str, data: Value) -> Value {
        let command = self.hear().await;
        assert_eq!(command["type"], kind);
        let id = &command["id"];
        self.say(json!({"id": id, "type": "response", "success": true, "data": data}))
            .await;
        command
    }

    /// The scout wants to use a tool. Returns what GRUVE answers.
    async fn ask(&mut self, tool: &str, arguments: Value) -> Value {
        self.say(json!({
            "type": "tool_approval_request", "id": "ask", "toolName": tool, "args": arguments,
        }))
        .await;
        let answer = self.hear().await;
        assert_eq!(answer["type"], "tool_approval_response");
        assert_eq!(answer["id"], "ask");
        answer
    }

    async fn write(&mut self, text: &str) {
        let content =
            json!([{"type": "thinking", "thinking": "Hm."}, {"type": "text", "text": text}]);
        self.say(json!({
            "type": "message_end", "message": {"role": "assistant", "content": content},
        }))
        .await;
    }

    async fn end(&mut self, result: Value) {
        let mut frame = result;
        frame["type"] = json!("prompt_result");
        frame["id"] = json!("job-1");
        self.say(frame).await;
    }
}

fn open() -> (NeoPi, Script) {
    let (ours, theirs) = duplex(1 << 20);
    let (output, input) = split(ours);
    let (commands, frames) = split(theirs);
    let commands = BufReader::new(commands).lines();
    let neopi = NeoPi::over(BufReader::new(output), input);
    (neopi, Script { commands, frames })
}

fn job() -> Job {
    Job {
        task: "Find that thread.".to_owned(),
        pictures: vec![vec![1, 2, 3]],
    }
}

/// Runs the job against a script. Returns the report or the failure, and the progress.
async fn play<F>(script: impl FnOnce(Script) -> F) -> (Result<String, Failure>, Vec<News>)
where
    F: Future<Output = Script>,
{
    let (mut neopi, theirs) = open();
    let news = RefCell::new(vec![]);
    let tell = |it| news.borrow_mut().push(it);
    let job = job();
    let script = script(theirs);
    // The script comes back, so that NeoPi seems to live until the job has ended.
    let (ended, _script) = tokio::join!(work(&mut neopi, 1, &job, &tell), script);
    (ended, news.into_inner())
}

#[tokio::test]
async fn a_scout_with_any_other_tool_is_refused() {
    for (tools, is_fine) in [
        (vec!["read", "web_search"], true),
        (vec!["read"], false),
        (vec!["bash", "read", "web_search"], false),
    ] {
        let (mut neopi, mut script) = open();
        let theirs = async {
            script.say(json!({"type": "ready"})).await;
            script.grant("negotiate_protocol", json!({})).await;
            let handler = script.grant("set_approval_handler", json!({})).await;
            assert_eq!(handler["handler"], "host");
            let tools: Vec<_> = tools.iter().map(|it| json!({"name": it})).collect();
            script.grant("get_state", json!({"dumpTools": tools})).await;
            if is_fine {
                script.grant("set_event_filter", json!({})).await;
            }
        };
        let (greeted, ()) = tokio::join!(greet(&mut neopi), theirs);
        assert_eq!(greeted.is_ok(), is_fine, "{tools:?}");
    }
}

#[tokio::test]
async fn the_last_message_is_the_report() {
    let (ended, news) = play(|mut script| async {
        let prompt = script.hear().await;
        assert_eq!(prompt["message"], "Find that thread.");
        let picture = json!([{"type": "image", "mimeType": "image/jpeg", "data": "AQID"}]);
        assert_eq!(prompt["images"], picture);

        script.write("I will search.").await;
        let answer = script.ask("web_search", json!({"query": "thread"})).await;
        assert_eq!(answer["decision"], "allow_once");
        let answer = script.ask("read", json!({"path": "/etc/passwd"})).await;
        assert_eq!(answer["decision"], "deny");
        assert!(
            answer["reason"]
                .as_str()
                .unwrap()
                .contains("Files are closed")
        );
        let page = json!({"path": "https://example.org/thread"});
        assert_eq!(script.ask("read", page).await["decision"], "allow_once");
        script.write("It is at https://example.org/thread.").await;
        script.end(json!({"status": "completed"})).await;
        script
    })
    .await;

    let report = ended.ok().unwrap();
    assert_eq!(report, "It is at https://example.org/thread.");
    let shown = ["Searching for thread", "Reading example.org"];
    let shown = shown.map(|it| News::Progress(it.to_owned()));
    assert_eq!(news, shown);
}

#[tokio::test]
async fn a_failure_says_why() {
    let results = [
        (
            json!({"status": "error", "error": {"message": "quota used up"}}),
            "The scout did not finish: quota used up",
        ),
        (
            json!({"status": "aborted"}),
            "The scout did not finish: nobody said why",
        ),
        (
            json!({"status": "completed"}),
            "The scout did not finish: it ended without a word",
        ),
    ];
    for (result, why) in results {
        let (ended, _) = play(|mut script| async {
            script.hear().await;
            script.end(result).await;
            script
        })
        .await;
        let failure = ended.err().unwrap();
        assert_eq!(failure.outcome, Outcome::Failed);
        assert_eq!(failure.why, why);
    }

    let (ended, _) = play(|mut script| async {
        script.hear().await;
        script
            .say(json!({"type": "response", "id": "job-1", "success": false, "error": "No model"}))
            .await;
        script
    })
    .await;
    assert_eq!(
        ended.err().unwrap().why,
        "The scout did not finish: No model"
    );

    let (ended, _) = play(|mut script| async {
        script.hear().await;
        let data = json!({"agentInvoked": false});
        script
            .say(json!({"type": "response", "id": "job-1", "success": true, "data": data}))
            .await;
        script
    })
    .await;
    assert_eq!(
        ended.err().unwrap().why,
        "The scout did not finish: it did not begin"
    );
}

#[tokio::test(start_paused = true)]
async fn only_silence_ends_a_long_job() {
    let began = Instant::now();
    let (ended, _) = play(|mut script| async {
        script.hear().await;
        for _ in 0..3 {
            tokio::time::sleep(Duration::from_secs(14 * 60)).await;
            script.say(json!({"type": "message_update"})).await;
        }
        script
    })
    .await;
    assert_eq!(ended.err().unwrap().outcome, Outcome::TimedOut);
    assert_eq!(began.elapsed().as_secs(), (3 * 14 + 15) * 60);
}

#[tokio::test(start_paused = true)]
async fn a_scout_that_never_listens_is_given_up() {
    let (mut neopi, _script) = open();
    let job = Job {
        pictures: vec![vec![0; 1 << 20]],
        ..job()
    };
    let began = Instant::now();
    let ended = work(&mut neopi, 1, &job, &|_| ()).await;
    assert_eq!(ended.err().unwrap().outcome, Outcome::TimedOut);
    assert_eq!(began.elapsed(), TO_SEND);
}

#[tokio::test(start_paused = true)]
async fn it_has_to_write_once_it_has_looked_at_enough() {
    let began = Instant::now();
    let (ended, _) = play(|mut script| async {
        script.hear().await;
        for _ in 0..MOST_CALLS {
            script.ask("web_search", json!({"query": "more"})).await;
        }
        // It goes on asking, and every question is a sign of life.
        for _ in 0..4 {
            tokio::time::sleep(Duration::from_secs(60)).await;
            script.ask("web_search", json!({"query": "more"})).await;
        }
        script
    })
    .await;
    let failure = ended.err().unwrap();
    assert_eq!(failure.outcome, Outcome::TimedOut);
    assert_eq!(began.elapsed(), TO_REPORT);
    assert!(failure.why.contains("wrote no report"), "{}", failure.why);
}

#[tokio::test]
async fn only_its_own_words_and_end_count() {
    for says_something in [true, false] {
        let (ended, _) = play(|mut script| async move {
            script.hear().await;
            script
                .say(json!({"type": "prompt_result", "id": "job-0", "status": "error"}))
                .await;
            script.write("An old report.").await;
            let begun = json!({"type": "response", "id": "job-1", "success": true});
            script.say(begun).await;
            if says_something {
                script.write("Here it is.").await;
            }
            script.end(json!({"status": "completed"})).await;
            script
        })
        .await;
        let expected = says_something.then_some("Here it is.");
        assert_eq!(ended.ok().as_deref(), expected);
    }
}

#[tokio::test]
async fn it_cannot_look_for_ever() {
    let (ended, _) = play(|mut script| async {
        script.hear().await;
        for call in 0..=MOST_CALLS {
            let answer = script.ask("web_search", json!({"query": "more"})).await;
            let is_enough = answer["reason"] == ENOUGH;
            assert_eq!(is_enough, call == MOST_CALLS);
        }
        script.write("This is all.").await;
        script.end(json!({"status": "completed"})).await;
        script
    })
    .await;
    assert_eq!(ended.ok().unwrap(), "This is all.");
}
