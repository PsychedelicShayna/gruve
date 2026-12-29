//! Carrying things from one canvas to another. Part of the experiment with groups of canvases (`--groups`).
//!
//! What crosses is always a surface, whole or cut down to the things that were asked for, and it arrives as a new
//! surface: no id of a thing is rewritten. Everything here is a function of stages, with no file and no hub. The
//! order that keeps a move from losing anything is the caller's: `carry`, `land`, save, `arrived`, and only then
//! `without` at the place the things came from.
#![allow(dead_code, reason = "skeleton: the transfer is built in the tools part")]

use std::path::Path;

use serde_json::Value;

use crate::names::Names;
use crate::stage::{Stage, Surface};

/// What was taken up from a canvas, ready to be put on another. The canvas it came from is as it was.
#[derive(Clone, Debug, PartialEq)]
pub struct Carried {
    /// The surface that crosses, whole or with only what was asked for and what that needs.
    pub surface: Surface,
    /// The surfaces its embeds show. They cross with it, because an embed without its surface shows nothing.
    pub shown: Vec<Surface>,
    /// The ids of the things that were asked for. All things of the surface, if none were named.
    pub asked: Vec<String>,
    /// The ids of things that were not asked for and came along, because one that was asked for is anchored to them:
    /// the column of a task, the group of a card.
    pub along: Vec<String>,
    /// The pictures these things show, by their hashes. Their files have to be where the other canvas keeps its own.
    pub pictures: Vec<String>,
}

/// What a stage looks like with something put on it.
#[derive(Clone, Debug, PartialEq)]
pub struct Landed {
    pub stage: Stage,
    /// The id the surface got there. Its own, or that with a number if there is or was a surface of that name.
    pub surface: String,
    /// Surfaces that got another id than they had, old and new. Embeds that showed them show them still.
    pub renamed: Vec<(String, String)>,
}

/// Whether a surface is a chat, by the test the chats use themselves. A chat is never carried anywhere, and nothing of
/// what it shows is told about another canvas.
pub fn is_chat(surface: &Surface) -> bool {
    surface.module == crate::modules::chat::NAME
}

/// Takes up a surface, or `things` of it (ids or numbers such as `#3`, as `Surface::resolve` reads them), together
/// with everything those are anchored to. Refuses a chat, a surface or thing that is not there, and an empty list.
/// The stage is not changed.
pub fn carry(stage: &Stage, surface: &str, things: Option<&[String]>) -> Result<Carried, String> {
    // skeleton (tools)
    let _ = (stage, surface, things);
    Err("Nothing was moved: moving between canvases is not built yet.".into())
}

/// Puts what was carried on a stage as a new surface, which is not put in view. The surface and those its embeds show
/// get ids that neither the stage nor `names` have had, and the embeds are pointed at the new ids. Refuses when the
/// stage would hold more surfaces than it may, and when the result is no stage that loads. The stage is not changed.
pub fn land(stage: &Stage, names: &Names, carried: &Carried) -> Result<Landed, String> {
    // skeleton (tools)
    let _ = (stage, names, carried);
    Err("Nothing was moved: moving between canvases is not built yet.".into())
}

/// Whether everything that was asked for is on `surface` of `stage`, with what it is anchored to. This is asked of the
/// stage as it was read back after saving, before anything is removed where the things came from.
pub fn arrived(stage: &Stage, surface: &str, carried: &Carried) -> Result<(), String> {
    // skeleton (tools)
    let _ = (stage, surface, carried);
    Err("moving between canvases is not built yet".into())
}

/// The stage a move leaves behind: without the things that were asked for, or without the whole surface if none were
/// named. What came along stays, because other things are anchored to it. For a canvas that is not open.
pub fn without(stage: &Stage, carried: &Carried, whole: bool) -> Result<Stage, String> {
    // skeleton (tools)
    let _ = (stage, carried, whole);
    Err("moving between canvases is not built yet".into())
}

/// The same as edits, for the canvas that is open: `Hub::edit_for` applies them as one step that can be undone.
pub fn removal(carried: &Carried, whole: bool) -> Vec<Value> {
    // skeleton (tools)
    let _ = (carried, whole);
    vec![]
}

/// Copies the files of `pictures` from the folder of one canvas to that of another, so that what arrives can be shown
/// there. `from` and `to` are the files of the two canvases. Nothing is copied that is there already, and a picture
/// that is missing at the source is a refusal.
pub fn bring_pictures(from: &Path, to: &Path, pictures: &[String]) -> Result<(), String> {
    // skeleton (tools)
    let _ = (from, to, pictures);
    Err("moving between canvases is not built yet".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage::tests::stage;
    use serde_json::json;

    #[test]
    fn a_chat_is_known_by_the_test_of_the_chats() {
        let stage = stage(json!([{"op": "open", "surface": "s", "module": "board", "title": "Sign-up"}]));
        assert!(!is_chat(&stage.surfaces[0]));
        let chat = Surface { module: crate::modules::chat::NAME.into(), ..stage.surfaces[0].clone() };
        assert!(is_chat(&chat));
    }
}
