//! Orders that were not carried out, from the time when every start of the service had a folder of
//! its own.
//!
//! They can only be listed. Their numbers mean nothing any more, so whoever wants one carried out
//! types it again.

use std::io;

use gruve_events::{KeptWhy, Rest};
use gruve_journal::{Journal, Order};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::folders::{Folders, Start};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EarlierOrder {
    pub began_at: Timestamp,
    pub why: KeptWhy,
    pub text: String,
}

/// Nothing if it was carried out or given up.
fn find_unfinished(order: &Order) -> Option<EarlierOrder> {
    let why = match order.rest {
        Some(Rest::Kept(why)) => why,
        // GRUVE ended before the order did.
        None => KeptWhy::Restarted,
        Some(_) => return None,
    };
    Some(EarlierOrder {
        began_at: order.began_at,
        why,
        text: order.typed.clone().unwrap_or_default(),
    })
}

fn read_start(start: &Start) -> io::Result<Vec<EarlierOrder>> {
    let mut journal = Journal::open(&start.disk, &start.undecided)?;
    journal.tidy(Timestamp::now())?;
    Ok(journal.orders().filter_map(find_unfinished).collect())
}

/// Only the running service may call this, because it opens the journals. It also removes what
/// is too old.
pub fn read_earlier_orders(folders: &Folders) -> io::Result<Vec<EarlierOrder>> {
    let mut orders = Vec::new();
    for start in folders.find_earlier_starts()? {
        orders.extend(read_start(&start)?);
    }
    orders.sort_by_key(|order| order.began_at);
    Ok(orders)
}

#[cfg(test)]
mod tests {
    use gruve_events::{Began, Envelope, Event, UttId, VERSION};

    use super::*;

    /// Order 1 of a start, typed and meant for the assistant.
    fn type_order(journal: &mut Journal, text: &str) -> io::Result<()> {
        let utt = UttId(1);
        let typed = Event::Typed {
            text: text.to_owned(),
        };
        let began = Event::UttBegan {
            utt,
            began: Began::Typed,
            from: 0,
        };
        for (seq, cause, event) in [(1, None, typed), (2, Some(1), began)] {
            let envelope = Envelope {
                v: VERSION,
                seq,
                mono_ms: 0,
                audio: 0,
                cause,
                event,
            };
            // A full disk refuses the log as well.
            let _ = journal.append(&envelope);
        }
        journal.keep(utt)
    }

    #[test]
    fn an_order_that_never_reached_the_disk_survives_the_next_starts() {
        let folder = tempfile::tempdir().unwrap();
        let folders = Folders::below(folder.path());
        let first = folders.begin_start().unwrap();
        let mut journal = Journal::open(&first.disk, &first.undecided).unwrap();
        type_order(&mut journal, "The first.").unwrap();

        // The disk is full during the second start: where its folder was is a file.
        let second = folders.begin_start().unwrap();
        let mut journal = Journal::open(&second.disk, &second.undecided).unwrap();
        std::fs::remove_dir_all(&second.disk).unwrap();
        std::fs::write(&second.disk, "").unwrap();
        type_order(&mut journal, "The second.").unwrap_err();
        std::fs::remove_file(&second.disk).unwrap();
        std::fs::create_dir(&second.disk).unwrap();

        folders.begin_start().unwrap();
        for _ in 0..2 {
            let mut texts: Vec<_> = read_earlier_orders(&folders)
                .unwrap()
                .into_iter()
                .map(|order| order.text)
                .collect();
            texts.sort();
            assert_eq!(texts, ["The first.", "The second."]);
        }
    }
}
