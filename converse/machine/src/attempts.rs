//! Whose work something is, and whether it is still allowed.
//!
//! The assistant never says for which order it does something. So every job and every question
//! remembers all attempts to send an order that the assistant may have had in mind. Everything
//! else follows from that:
//!
//! - It is allowed while there is such an attempt, and none of them was taken back.
//! - It is certainly for an order if all of them are attempts to send that order.
//! - It may be for an order if one of them is.
//!
//! An attempt that was refused never arrived, so it is forgotten and counts nowhere.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use gruve_events::{PromptId, UttId};

/// The attempts that something may be about.
#[derive(Clone, Debug, Default)]
pub(crate) struct Origin(BTreeMap<PromptId, Bond>);

/// How likely it is about one of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Bond {
    /// Most likely it is about something else. That one was done before, or in the turn before, and
    /// nobody can tell which.
    Weak,
    Plain,
}

impl Origin {
    pub(crate) fn add(&mut self, attempt: PromptId, bond: Bond) {
        let known = self.0.entry(attempt).or_insert(bond);
        *known = bond.max(*known);
    }

    pub(crate) fn join(&mut self, other: &Origin) {
        for (attempt, bond) in &other.0 {
            self.add(*attempt, *bond);
        }
    }

    /// It is hardly about any of them, but it can be.
    pub(crate) fn join_weakly(&mut self, other: &Origin) {
        for attempt in other.0.keys() {
            self.add(*attempt, Bond::Weak);
        }
    }

    pub(crate) fn weaken(&self) -> Origin {
        let mut weak = Origin::default();
        weak.join_weakly(self);
        weak
    }

    /// Whether it is surely about one of these.
    pub(crate) fn is_about(&self, others: &Origin) -> bool {
        let mut plain = self.0.iter().filter(|(_, bond)| **bond == Bond::Plain);
        plain.any(|(attempt, _)| others.has(*attempt))
    }

    pub(crate) fn retain(&mut self, is_kept: impl Fn(PromptId) -> bool) {
        self.0.retain(|attempt, _| is_kept(*attempt));
    }

    pub(crate) fn remove(&mut self, others: &Origin) {
        self.0.retain(|attempt, _| !others.has(*attempt));
    }

    pub(crate) fn has(&self, attempt: PromptId) -> bool {
        self.0.contains_key(&attempt)
    }
}

#[derive(Debug)]
struct Attempt {
    order: UttId,
    /// The event with which it was ordered.
    ordered_seq: u64,
    /// When the person last asked for it, or allowed a step of it.
    renewed_ms: u64,
    /// The assistant has it for certain.
    is_confirmed: bool,
    is_taken_back: bool,
    /// Its turn ended, so it was taken for done or failed. Its own result has not come yet, and
    /// can still say that somebody stopped it.
    is_result_open: bool,
}

/// Every attempt to send an order that was not refused.
#[derive(Debug, Default)]
pub(crate) struct Attempts(BTreeMap<PromptId, Attempt>);

impl Attempts {
    pub(crate) fn begin(&mut self, attempt: PromptId, order: UttId, ordered_seq: u64, now_ms: u64) {
        self.0.insert(
            attempt,
            Attempt {
                order,
                ordered_seq,
                renewed_ms: now_ms,
                is_confirmed: false,
                is_taken_back: false,
                is_result_open: false,
            },
        );
    }

    pub(crate) fn confirm(&mut self, attempt: PromptId, now_ms: u64) {
        if let Some(attempt) = self.0.get_mut(&attempt) {
            attempt.is_confirmed = true;
            attempt.renewed_ms = now_ms;
        }
    }

    pub(crate) fn is_unconfirmed(&self, attempt: PromptId) -> bool {
        self.0.get(&attempt).is_some_and(|it| !it.is_confirmed)
    }

    pub(crate) fn forget(&mut self, attempt: PromptId) {
        self.0.remove(&attempt);
    }

    pub(crate) fn renew(&mut self, origin: &Origin, now_ms: u64) {
        for id in origin.0.keys() {
            if let Some(attempt) = self.0.get_mut(id) {
                attempt.renewed_ms = now_ms;
            }
        }
    }

    pub(crate) fn take_back(&mut self, order: UttId) {
        for attempt in self.0.values_mut() {
            attempt.is_taken_back |= attempt.order == order;
        }
    }

    pub(crate) fn take_all_back(&mut self) {
        for attempt in self.0.values_mut() {
            attempt.is_taken_back = true;
        }
    }

    pub(crate) fn expect_result(&mut self, attempt: PromptId) {
        if let Some(attempt) = self.0.get_mut(&attempt) {
            attempt.is_result_open = true;
        }
    }

    /// The assistant is gone. A result that still comes is about that.
    pub(crate) fn expect_no_results(&mut self) {
        for attempt in self.0.values_mut() {
            attempt.is_result_open = false;
        }
    }

    /// The order whose result was still open, now that it has come. It says nothing about an order
    /// that was sent again since.
    pub(crate) fn take_result(&mut self, id: PromptId) -> Option<UttId> {
        let attempt = self.0.get_mut(&id)?;
        let order = attempt.order;
        let was_open = std::mem::take(&mut attempt.is_result_open);
        let is_newest = self.0.range(id..).skip(1).all(|(_, it)| it.order != order);
        (was_open && is_newest).then_some(order)
    }

    pub(crate) fn find_order(&self, attempt: PromptId) -> Option<UttId> {
        self.0.get(&attempt).map(|attempt| attempt.order)
    }

    fn find_attempts(&self, origin: &Origin) -> impl Iterator<Item = &Attempt> {
        origin.0.keys().filter_map(|id| self.0.get(id))
    }

    pub(crate) fn is_any_taken_back(&self, origin: &Origin) -> bool {
        self.find_attempts(origin)
            .any(|attempt| attempt.is_taken_back)
    }

    pub(crate) fn allows(&self, origin: &Origin) -> bool {
        self.find_attempts(origin).next().is_some() && !self.is_any_taken_back(origin)
    }

    pub(crate) fn may_be_for(&self, origin: &Origin, order: UttId) -> bool {
        self.find_attempts(origin)
            .any(|attempt| attempt.order == order)
    }

    pub(crate) fn is_certainly_for(&self, origin: &Origin, order: UttId) -> bool {
        self.may_be_for(origin, order)
            && self
                .find_attempts(origin)
                .all(|attempt| attempt.order == order)
    }

    /// The newest order behind it, if possible one that it is likely about.
    pub(crate) fn find_newest_order(&self, origin: &Origin) -> Option<UttId> {
        let known = origin.0.iter().filter(|(id, _)| self.0.contains_key(id));
        let (newest, _) = known.max_by_key(|(id, bond)| (**bond, **id))?;
        self.find_order(*newest)
    }

    /// Which others it may be about just as well.
    pub(crate) fn list_other_orders(&self, origin: &Origin, order: UttId) -> Vec<UttId> {
        let plain = origin.0.iter().filter(|(_, bond)| **bond == Bond::Plain);
        let orders = plain.filter_map(|(id, _)| self.find_order(*id));
        let others: BTreeSet<_> = orders.filter(|it| *it != order).collect();
        others.into_iter().collect()
    }

    /// The part that is still allowed. New work can only be for that. If somebody stopped the rest,
    /// a weak bond is not enough, because then the work is most likely for what was stopped.
    /// When the newest order was given that it is surely about.
    pub(crate) fn find_newest_seq(&self, origin: &Origin) -> Option<u64> {
        let plain = origin.0.iter().filter(|(_, bond)| **bond == Bond::Plain);
        let attempts = plain.filter_map(|(id, _)| self.0.get(id));
        attempts.map(|it| it.ordered_seq).max()
    }

    pub(crate) fn keep_allowed(&self, origin: &Origin) -> Origin {
        let least = match self.is_any_taken_back(origin) {
            true => Bond::Plain,
            false => Bond::Weak,
        };
        let bonds = origin.0.iter().map(|(id, bond)| (*id, *bond));
        let is_allowed = |(id, bond): &(PromptId, Bond)| {
            *bond >= least && self.0.get(id).is_some_and(|it| !it.is_taken_back)
        };
        Origin(bonds.filter(is_allowed).collect())
    }

    /// All that nobody has stopped. New work can be for any of it, however unlikely.
    pub(crate) fn keep_live(&self, origin: &Origin) -> Origin {
        let bonds = origin.0.iter().map(|(id, bond)| (*id, *bond));
        let is_live =
            |(id, _): &(PromptId, Bond)| self.0.get(id).is_some_and(|it| !it.is_taken_back);
        Origin(bonds.filter(is_live).collect())
    }

    pub(crate) fn is_older_than(&self, origin: &Origin, age: Duration, now_ms: u64) -> bool {
        let is_old = |attempt: &Attempt| {
            u128::from(now_ms.saturating_sub(attempt.renewed_ms)) > age.as_millis()
        };
        self.find_attempts(origin).all(is_old)
    }
}
