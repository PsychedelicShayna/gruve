use super::{Event, KEYS, Operation, Request, Session, SinkError};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Reject {
    Invalid(&'static str),
    UnknownAction,
    Revoked,
    Sink(SinkError),
}

impl Session {
    pub(super) fn handle(
        &mut self,
        request: Request,
        valid: impl Fn() -> bool,
    ) -> Result<(), Reject> {
        use Operation::{Press, Release, Tap};
        use Reject::Invalid;
        if let Request::Action(name) = &request
            && !self.sink.allows_action(name)
        {
            return Err(Reject::UnknownAction);
        }
        if !valid() {
            return Err(Reject::Revoked);
        }
        let mut send = |event| self.sink.dispatch(event).map_err(Reject::Sink);
        match request {
            Request::Heartbeat => Ok(()),
            Request::Move { x, y } => {
                if !(-2048..=2048).contains(&x) || !(-2048..=2048).contains(&y) {
                    return Err(Invalid("motion out of range"));
                }
                send(Event::Move { x, y })
            }
            Request::Button { button, action } => {
                let operation = match (button, action) {
                    (1..=3, 0) => Release,
                    (1..=3, 1) => Press,
                    (1..=7, 2) => Tap,
                    _ => return Err(Invalid("invalid button")),
                };
                let event = Event::Button { button, operation };
                if button > 3 {
                    return send(event);
                }
                let held = &mut self.holds.buttons[usize::from(button) - 1];
                if operation == Tap && *held {
                    return Err(Invalid("button already held"));
                }
                if operation != Tap && *held == (operation == Press) {
                    return Ok(());
                }
                // Record uncertainty before entering the adapter. Even a
                // failed click can leave the button down.
                *held = true;
                send(event)?;
                *held = operation == Press;
                Ok(())
            }
            Request::Key {
                key: id,
                modifiers,
                action,
            } => {
                if !(1..=KEYS as u16).contains(&id) || modifiers > 15 || action > 2 {
                    return Err(Invalid("invalid key action"));
                }
                let held = &mut self.holds.keys[usize::from(id) - 1];
                let (operation, modifiers) = match (action, *held) {
                    (0, _) => (Tap, modifiers),
                    (1, None) => (Press, modifiers),
                    (2, Some(original)) => (Release, original),
                    _ => return Ok(()),
                };
                let prior = held.replace(held.unwrap_or(0) | modifiers);
                send(Event::Key {
                    id,
                    modifiers,
                    operation,
                })?;
                *held = match operation {
                    Press => Some(modifiers),
                    Release => None,
                    Tap => prior,
                };
                Ok(())
            }
            Request::Text(text) => {
                if !text.is_empty()
                    && self
                        .holds
                        .keys()
                        .any(|(id, _)| !matches!(id,109..=117|119..=121))
                {
                    return Err(Reject::Sink(SinkError::Failed));
                }
                // A completed group is a release barrier. A revoke may
                // finish that group but cannot dispatch the next one.
                let mut tail = text.as_str();
                while !tail.is_empty() {
                    if !valid() {
                        return Err(Reject::Revoked);
                    }
                    let boundary = tail.char_indices().nth(4).map_or(tail.len(), |(i, _)| i);
                    send(Event::Text(&tail[..boundary]))?;
                    tail = &tail[boundary..];
                }
                Ok(())
            }
            Request::Action(name) => send(Event::Action(&name)),
            _ => Err(Invalid("unsupported input operation")),
        }
    }
}
