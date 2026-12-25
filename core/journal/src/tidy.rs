//! What is removed, and when.

use std::io;

use gruve_events::{Rest, UttId};
use jiff::{SignedDuration, Timestamp, tz::TimeZone};

use crate::folders::{Folders, Order};
use crate::log::Log;

const FINISHED_FOR: SignedDuration = SignedDuration::from_hours(7 * 24);
const ONE_DAY: SignedDuration = SignedDuration::from_hours(24);
const SET_ASIDE_FOR: SignedDuration = ONE_DAY;
const FINISHED_BYTES: u64 = 500_000_000;

/// How much was removed.
#[derive(Debug, Default, PartialEq)]
pub struct Tidied {
    pub orders: usize,
    pub log_days: usize,
    pub word_days: usize,
}

pub fn tidy(
    folders: &mut Folders,
    log: &mut Log,
    words: &mut Log,
    now: Timestamp,
) -> io::Result<Tidied> {
    // First, so that no error below can keep words for longer than was promised.
    let week_ago = (now - FINISHED_FOR).to_zoned_datetime(TimeZone::system());
    let word_days = words.remove_before(week_ago.date())?;

    let old = find_removable(&folders.with_sizes()?, now);
    for utt in &old {
        folders.forget(*utt)?;
    }

    // The log must reach back as far as the oldest order that can still be sent.
    // One more day, because an order can begin right at midnight.
    let oldest_order = folders
        .with_sizes()?
        .first()
        .map(|(order, _)| order.began_at);
    let first_needed = oldest_order.unwrap_or(now).min(now - FINISHED_FOR) - ONE_DAY;
    let log_days = log.remove_before(first_needed.to_zoned_datetime(TimeZone::system()).date())?;

    // Last, because the clean-up may have made room.
    folders.finish_moves()?;

    Ok(Tidied {
        orders: old.len(),
        log_days,
        word_days,
    })
}

/// `orders` are sorted, oldest first.
fn find_removable(orders: &[(&Order, u64)], now: Timestamp) -> Vec<UttId> {
    let age = |order: &Order| now.duration_since(order.changed_at);
    // What is old goes anyway, so only the rest has to fit.
    let mut too_many_bytes = orders
        .iter()
        .filter(|(order, _)| order.rest == Some(Rest::Done) && age(order) <= FINISHED_FOR)
        .map(|(_, bytes)| bytes)
        .sum::<u64>()
        .saturating_sub(FINISHED_BYTES);

    let mut removable = Vec::new();
    for (order, bytes) in orders {
        let is_removable = match order.rest {
            // Still on its way, or waiting to be sent again.
            None | Some(Rest::Kept(_)) => false,
            Some(Rest::Done) if age(order) > FINISHED_FOR => true,
            Some(Rest::Done) => {
                let is_too_much = too_many_bytes > 0;
                too_many_bytes = too_many_bytes.saturating_sub(*bytes);
                is_too_much
            }
            Some(Rest::Parked | Rest::Dropped | Rest::Empty) => age(order) > SET_ASIDE_FOR,
        };
        if is_removable {
            removable.push(order.utt);
        }
    }
    removable
}

#[cfg(test)]
mod tests {
    use super::*;
    use gruve_events::{Began, KeptWhy, Stage};

    fn order(utt: u64, rest: Option<Rest>, days_old: i64) -> Order {
        let then = Timestamp::UNIX_EPOCH + SignedDuration::from_hours((100 - days_old) * 24);
        Order {
            utt: UttId(utt),
            began: Began::Key,
            for_us: true,
            ending: None,
            stage: Stage::Sent,
            rest,
            segments: Default::default(),
            whole: None,
            cleaned: None,
            typed: None,
            earlier_samples: 0,
            began_at: then,
            changed_at: then,
        }
    }

    #[test]
    fn only_what_is_finished_or_set_aside_grows_old() {
        let kept = order(1, Some(Rest::Kept(KeptWhy::MaybeSent)), 90);
        let unfinished = order(2, None, 80);
        let old = order(3, Some(Rest::Done), 8);
        let recent = order(4, Some(Rest::Done), 6);
        let parked = order(5, Some(Rest::Parked), 2);
        let orders = [&kept, &unfinished, &old, &recent, &parked].map(|order| (order, 1000));

        let now = Timestamp::UNIX_EPOCH + SignedDuration::from_hours(100 * 24);
        assert_eq!(find_removable(&orders, now), [UttId(3), UttId(5)]);
    }

    #[test]
    fn too_many_bytes_remove_the_oldest_finished_orders_first() {
        let kept = order(1, Some(Rest::Kept(KeptWhy::MicLost)), 5);
        let first = order(2, Some(Rest::Done), 4);
        let second = order(3, Some(Rest::Done), 3);
        let third = order(4, Some(Rest::Done), 2);
        let orders = [&kept, &first, &second, &third].map(|order| (order, 200_000_000));

        let now = Timestamp::UNIX_EPOCH + SignedDuration::from_hours(100 * 24);
        assert_eq!(find_removable(&orders, now), [UttId(2)]);

        // What goes because of its age makes room, whatever its place in the list.
        let expired = order(5, Some(Rest::Done), 8);
        let orders = [&first, &second, &expired].map(|order| (order, 200_000_000));
        assert_eq!(find_removable(&orders, now), [UttId(5)]);
    }
}
