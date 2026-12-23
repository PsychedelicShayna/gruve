//! Orders from earlier starts that were not carried out.
//!
//! Temporary: until the machine can restore itself, they can only be listed. Their numbers mean
//! nothing any more, so whoever wants one carried out types it again.

use std::io;
use std::path::PathBuf;

use gruve_events::{KeptWhy, Rest};
use gruve_journal::{Journal, Order};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::folders::Folders;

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

fn read_start(start: PathBuf, folders: &Folders) -> io::Result<Vec<EarlierOrder>> {
    let mut journal = Journal::open(&start, &folders.undecided())?;
    journal.tidy(Timestamp::now())?;
    Ok(journal.orders().filter_map(find_unfinished).collect())
}

/// Only the running service may call this, because it opens the journals. It also removes what
/// is too old.
pub fn read_earlier_orders(folders: &Folders) -> io::Result<Vec<EarlierOrder>> {
    let mut orders = Vec::new();
    for start in folders.find_earlier_starts()? {
        orders.extend(read_start(start, folders)?);
    }
    orders.sort_by_key(|order| order.began_at);
    Ok(orders)
}
