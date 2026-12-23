//! Reads the arguments of a tool call. Whatever is wrong with them comes back as a sentence
//! that lets the model correct its call.

use gruve_events::{Kind, Outcome, Purpose, Report, State, Step, Tool, WorkerId};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::schema::{check, without_nulls};
use crate::{result_tool, tools, worker_name};

#[derive(Deserialize)]
struct SpeakArguments {
    text: Option<String>,
    worker: Option<String>,
    purpose: Purpose,
}

#[derive(Deserialize)]
struct DelegateArguments {
    task: String,
    kind: Option<Kind>,
    #[serde(default)]
    steps: Vec<Value>,
    worker: Option<String>,
    folder: Option<String>,
    #[serde(default)]
    stop: bool,
}

#[derive(Deserialize)]
struct ResultArguments {
    outcome: String,
    report: String,
    aloud: Option<String>,
}

/// What a worker handed in.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkerResult {
    pub outcome: Outcome,
    pub report: String,
    /// Text for the person's ears, word for word.
    pub aloud: Option<String>,
}

fn is_blank(text: &str) -> bool {
    text.trim().is_empty()
}

/// Optional text that says nothing counts as missing.
fn rm_blank(text: Option<String>) -> Option<String> {
    text.filter(|text| !is_blank(text))
}

fn read_checked<T: DeserializeOwned>(arguments: &Value, schema: &Value) -> Result<T, String> {
    let arguments = without_nulls(arguments);
    check(&arguments, schema, "")?;
    serde_json::from_value(arguments).map_err(|why| format!("The arguments do not fit: {why}."))
}

fn read_worker(name: Option<String>) -> Result<Option<WorkerId>, String> {
    let Some(name) = rm_blank(name) else {
        return Ok(None);
    };

    let number = name
        .strip_prefix('w')
        .and_then(|number| number.parse().ok());

    // Reading a number also accepts `+1` and `01`, which name no worker.
    match number.map(WorkerId) {
        Some(worker) if worker_name(worker) == name => Ok(Some(worker)),
        _ => Err("`worker` must be the name of a worker, for example w1.".to_owned()),
    }
}

/// A note may be the only thing the person hears. `received` and `progress` say enough alone,
/// and sending them back would only delay them.
fn read_report(report: Report) -> Result<Tool, String> {
    let says_enough_alone = matches!(report.state, State::Received | State::Progress);
    if is_blank(&report.note) && !says_enough_alone {
        return Err(
            "`note` is empty. Say in one sentence what happened or what you need.".to_owned(),
        );
    }

    Ok(Tool::Report(report))
}

fn read_speak(arguments: SpeakArguments) -> Result<Tool, String> {
    let text = rm_blank(arguments.text);
    let worker = read_worker(arguments.worker)?;

    match (&text, worker) {
        (None, None) => Err("Give `text`, or the `worker` whose text is to be read.".to_owned()),
        (Some(_), Some(_)) => Err("Give either `text` or `worker`, not both.".to_owned()),
        _ => Ok(Tool::Speak {
            text: text.unwrap_or_default(),
            worker,
            purpose: arguments.purpose,
        }),
    }
}

fn read_step(index: usize, written: Value) -> Result<Step, String> {
    let step: Step = serde_json::from_value(written.clone())
        .map_err(|why| format!("`steps[{index}]`: {why}."))?;

    // The schema allows every field in every step. One that its kind of step does not have
    // would be ignored, and something else would happen than was asked for.
    let known = json!(step);
    let surplus = written
        .as_object()
        .into_iter()
        .flat_map(|fields| fields.keys())
        .find(|name| known.get(name).is_none());

    match surplus {
        Some(name) => Err(format!(
            "`steps[{index}]`: {} has no `{name}`.",
            known["do"]
        )),
        None => Ok(step),
    }
}

fn read_delegate(arguments: DelegateArguments) -> Result<Tool, String> {
    let steps: Vec<_> = arguments
        .steps
        .into_iter()
        .enumerate()
        .map(|(index, step)| read_step(index, step))
        .collect::<Result<_, _>>()?;
    let worker = read_worker(arguments.worker)?;
    let folder = rm_blank(arguments.folder);
    let has_task = !is_blank(&arguments.task);
    let is_new = worker.is_none();

    if arguments.stop && is_new {
        return Err("Name the `worker` to stop.".to_owned());
    }

    if arguments.stop && !steps.is_empty() {
        return Err("A call can stop a worker or give `steps`, not both.".to_owned());
    }

    if !arguments.stop && !has_task && steps.is_empty() {
        return Err("Write down the `task`, or give `steps`.".to_owned());
    }

    // Steps alone act in the person's window, which is what `hands` are for.
    let kind = match arguments.kind {
        None if is_new && !has_task => Some(Kind::Hands),
        kind => kind,
    };

    if is_new && kind.is_none() {
        return Err("A new worker needs a `kind`: scout, hands or builder.".to_owned());
    }

    if is_new && kind == Some(Kind::Builder) && folder.is_none() {
        return Err("A builder needs the `folder` they named.".to_owned());
    }

    Ok(Tool::Delegate {
        task: rm_blank(Some(arguments.task)).unwrap_or_default(),
        kind,
        steps,
        worker,
        folder,
        stop: arguments.stop,
    })
}

/// Reads a call of `report`, `speak` or `delegate`. A `null` counts as missing.
pub fn read_call(name: &str, arguments: &Value) -> Tool {
    let definitions = tools();
    let schema = definitions
        .iter()
        .find(|definition| definition["name"] == name)
        .map(|definition| &definition["parameters"]);

    let read = match (name, schema) {
        ("report", Some(schema)) => read_checked(arguments, schema).and_then(read_report),
        ("speak", Some(schema)) => read_checked(arguments, schema).and_then(read_speak),
        ("delegate", Some(schema)) => read_checked(arguments, schema).and_then(read_delegate),
        _ => Err(format!("There is no tool called `{name}`.")),
    };

    read.unwrap_or_else(|why| Tool::Invalid {
        name: name.to_owned(),
        why: format!("{why} Nothing was done. Correct the call and repeat it."),
    })
}

fn read_work(arguments: &Value) -> Result<WorkerResult, String> {
    let arguments: ResultArguments = read_checked(arguments, &result_tool()["parameters"])?;

    if is_blank(&arguments.report) {
        return Err("`report` is empty. Say what you found, or why it failed.".to_owned());
    }

    let outcome = match arguments.outcome.as_str() {
        "done" => Outcome::Finished,
        "partly" => Outcome::Partly,
        _ => Outcome::Failed,
    };

    Ok(WorkerResult {
        outcome,
        report: arguments.report,
        aloud: rm_blank(arguments.aloud),
    })
}

/// Reads a worker's call of `result`. The error is a sentence for the worker.
pub fn read_result(arguments: &Value) -> Result<WorkerResult, String> {
    read_work(arguments).map_err(|why| format!("{why} Correct the call and repeat it."))
}
