//! What the canvas knows about the assistant's session: its model, how long it thinks, and what else it offers.
//!
//! The assistant is asked after it has started, and again whenever something was set. Nothing here is saved.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Value, json};

use super::neopi::Refusal;
use super::session_context::Usage;

const STATE: &str = "get_state";
const LEVELS: &str = "get_available_thinking_levels";
const MODELS: &str = "get_available_models";

/// A model the assistant can run on. NeoPi tells much more about each, some of which no page should see.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Model {
    pub provider: String,
    pub id: String,
    /// What people call it.
    pub name: String,
    /// It can think before it answers.
    pub reasoning: bool,
    /// It can be served faster for a higher price.
    pub fast: bool,
    /// How many tokens it can keep in mind, if NeoPi knows.
    pub context: Option<u64>,
}

impl Model {
    fn read(model: &Value) -> Option<Self> {
        let text = |field: &str| model[field].as_str().filter(|text| !text.is_empty()).map(str::to_owned);
        let id = text("id")?;
        Some(Self {
            provider: text("provider")?,
            name: text("name").unwrap_or_else(|| id.clone()),
            id,
            reasoning: model["reasoning"] == true,
            fast: model["supportsFastMode"] == true,
            context: model["contextWindow"].as_u64(),
        })
    }
}

/// The session as far as the assistant has told. Everything is empty while it is away.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Session {
    /// The model it answers with now.
    pub model: Option<Model>,
    /// How long that may think: `off`, `low` and so on.
    pub thinking: Option<String>,
    /// Its fast mode is on, which serves a model faster that has no faster one of its own name.
    pub fast: bool,
    /// The levels of thinking this model can be set to.
    pub levels: Vec<String>,
    /// The models that could be chosen, as the account allows.
    pub models: Vec<Model>,
    /// The commands it was sent, and whether it has them. One it was never sent is not in here.
    pub commands: BTreeMap<String, bool>,
    /// The optional features it announced.
    pub capabilities: Vec<String>,
    /// The name NeoPi gives this session.
    pub id: Option<String>,
    /// Where NeoPi writes its transcript, if it writes one.
    pub file: Option<String>,
    /// How full its context was when it last told.
    pub usage: Option<Usage>,
}

impl Session {
    /// What to ask at the start. The assistant answers these at once.
    pub fn questions() -> Vec<Value> {
        Self::questions_after_a_change()
    }

    /// Asks for the models. The assistant only answers once it has found them all, and does nothing else meanwhile.
    pub fn models_question() -> Value {
        json!({"type": MODELS})
    }

    /// What to ask again when something was set, because the assistant may have settled on something else.
    pub fn questions_after_a_change() -> Vec<Value> {
        vec![json!({"type": STATE, "includeDump": false}), json!({"type": LEVELS})]
    }

    /// Whether this command can change what `questions_after_a_change` asks for.
    pub fn changes(command: &str) -> bool {
        const OTHERS: [&str; 5] = ["select_mixture", "new_session", "switch_session", "open_session", "fork"];
        command.starts_with("set_") || command.starts_with("cycle_") || OTHERS.contains(&command)
    }

    /// Takes in how a command went, whichever it was.
    pub fn learn(&mut self, command: &str, result: &Result<Value, Refusal>) {
        match result {
            Ok(_) | Err(Refusal::Refused(_)) => self.commands.insert(command.to_owned(), true),
            Err(Refusal::Unknown) => self.commands.insert(command.to_owned(), false),
            // That says nothing about the command.
            Err(Refusal::Late | Refusal::Away) => None,
        };
        // A question that failed changes nothing: what was known before may still be true. See `doubt`.
        let Ok(data) = result else { return };
        match command {
            STATE => {
                self.model = Model::read(&data["model"]);
                self.thinking = data["thinkingLevel"].as_str().map(str::to_owned);
                let text = |field: &str| data[field].as_str().filter(|text| !text.is_empty()).map(str::to_owned);
                (self.id, self.file) = (text("sessionId"), text("sessionFile"));
                self.usage = Usage::read(&data["contextUsage"]);
                self.fast = data["fastModeActive"] == true;
            }
            LEVELS => {
                let levels = data["levels"].as_array().into_iter().flatten();
                self.levels = levels.filter_map(Value::as_str).map(str::to_owned).collect();
            }
            MODELS => self.models = data["models"].as_array().into_iter().flatten().filter_map(Model::read).collect(),
            _ => {}
        }
    }

    /// A question that followed a change got no answer, so what it asks for is unknown instead of what it was before
    /// the change. The models stay, because nothing that is set changes them.
    pub fn doubt(&mut self, command: &str) {
        match command {
            STATE => (self.model, self.thinking, self.fast) = (None, None, false),
            LEVELS => self.levels.clear(),
            _ => {}
        }
    }

    /// Whether the assistant has this command, as far as that was found out.
    #[allow(dead_code)] // For whoever offers something only if the assistant can do it.
    pub fn has(&self, command: &str) -> Option<bool> {
        self.commands.get(command).copied()
    }

    /// One line for the log.
    pub fn summary(&self) -> String {
        let model = self.model.as_ref().map_or("no model".into(), |model| format!("{}/{}", model.provider, model.id));
        let thinking = self.thinking.as_deref().unwrap_or("unknown");
        let missing: Vec<_> = self.commands.iter().filter(|(_, has)| !**has).map(|(name, _)| name.as_str()).collect();
        let missing = if missing.is_empty() { String::new() } else { format!(" It lacks {}.", missing.join(", ")) };
        format!(
            "The assistant answers with {model}, thinking {thinking} of [{}], and offers {} models.{missing}",
            self.levels.join(" "),
            self.models.len()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_and_the_lists_are_taken_in_and_the_rest_of_a_model_is_left_out() {
        let mut session = Session::default();
        let model = json!({"provider": "p", "id": "m-1", "name": "M One", "reasoning": true, "supportsFastMode": true,
            "contextWindow": 1000, "baseUrl": "http://secret.example", "headers": {"authorization": "key"}});
        session.learn(STATE, &Ok(json!({"model": model, "thinkingLevel": "low"})));
        session.learn(LEVELS, &Ok(json!({"levels": ["off", "low", "high"]})));
        session.learn(MODELS, &Ok(json!({"models": [model, {"id": "nameless"}, {"provider": "p", "id": "m-2"}]})));
        let one = Model {
            provider: "p".into(),
            id: "m-1".into(),
            name: "M One".into(),
            reasoning: true,
            fast: true,
            context: Some(1000),
        };
        assert_eq!(session.model.as_ref(), Some(&one));
        assert_eq!(session.thinking.as_deref(), Some("low"));
        assert_eq!(session.levels, ["off", "low", "high"]);
        let two = Model { provider: "p".into(), id: "m-2".into(), name: "m-2".into(), ..Model::default() };
        assert_eq!(session.models, [one, two]);
        let page = serde_json::to_string(&session).unwrap();
        assert!(!page.contains("secret") && !page.contains("authorization"), "{page}");
        assert_eq!(
            session.summary(),
            "The assistant answers with p/m-1, thinking low of [off low high], and offers 2 models."
        );
    }

    #[test]
    fn the_state_tells_which_session_this_is_and_how_full_it_is() {
        let mut session = Session::default();
        let usage = json!({"tokens": 82000, "contextWindow": 200000, "percent": 41.0});
        let state = json!({"sessionId": "01a0c2d4", "sessionFile": "/sessions/a.jsonl", "contextUsage": usage});
        session.learn(STATE, &Ok(state));
        assert_eq!((session.id.as_deref(), session.file.as_deref()), (Some("01a0c2d4"), Some("/sessions/a.jsonl")));
        assert_eq!(session.usage, Some(Usage { tokens: Some(82000), window: 200_000, percent: Some(41.0) }));
        // A session that is not kept has no file, and the state says what holds now.
        session.learn(STATE, &Ok(json!({"sessionId": "01a0c2d4"})));
        assert_eq!((session.id.as_deref(), &session.file, &session.usage), (Some("01a0c2d4"), &None, &None));
    }

    #[test]
    fn only_an_answer_says_whether_a_command_is_there() {
        let mut session = Session::default();
        session.learn(STATE, &Err(Refusal::Unknown));
        session.learn("set_model", &Err(Refusal::Refused("Model not found: p/x".into())));
        session.learn(MODELS, &Err(Refusal::Late));
        session.learn(LEVELS, &Err(Refusal::Away));
        assert_eq!(
            [STATE, "set_model", MODELS, LEVELS].map(|name| session.has(name)),
            [Some(false), Some(true), None, None]
        );
        assert!(session.summary().ends_with("It lacks get_state."), "{}", session.summary());
        assert!(Session::changes("set_thinking_level") && Session::changes("cycle_model") && !Session::changes(STATE));
        assert!(Session::changes("select_mixture") && Session::changes("fork") && !Session::changes("get_messages"));
    }

    #[test]
    fn a_question_that_failed_keeps_what_was_known_unless_it_followed_a_change() {
        let mut session = Session::default();
        let model = json!({"provider": "p", "id": "m-1"});
        session.learn(STATE, &Ok(json!({"model": model, "thinkingLevel": "low"})));
        session.learn(LEVELS, &Ok(json!({"levels": ["off", "low"]})));
        session.learn(MODELS, &Ok(json!({"models": [model]})));
        session.learn(STATE, &Err(Refusal::Late));
        session.learn(LEVELS, &Err(Refusal::Refused("no".into())));
        session.learn(MODELS, &Err(Refusal::Late));
        assert_eq!(
            (session.model.is_some(), session.thinking.as_deref(), session.levels.len()),
            (true, Some("low"), 2)
        );
        [STATE, LEVELS, MODELS].into_iter().for_each(|command| session.doubt(command));
        assert_eq!((&session.model, &session.thinking, session.levels.len()), (&None, &None, 0));
        assert_eq!(session.models.len(), 1);
        // An answer that comes after all is taken in.
        session.learn(STATE, &Ok(json!({"model": model, "thinkingLevel": "low"})));
        assert_eq!(session.thinking.as_deref(), Some("low"));
    }
}
