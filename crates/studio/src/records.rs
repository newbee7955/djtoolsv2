//! Commands for the trusted owner window.
pub use crate::kb::records::*;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize)]
// The outer Studio command boxes each records request once. Boxing Edit
// again would add a second allocation to the common management action.
#[allow(clippy::large_enum_variant)]
pub enum Op {
    Refresh,
    Restore {
        id: i64,
        version: i64,
    },
    Browse(Query),
    Apply {
        query: Query,
        selected: Vec<Revision>,
        edit: Edit,
    },
    Assist {
        query: Query,
        selected: Vec<Revision>,
        selection: String,
    },
    Export {
        selected: Vec<Revision>,
        target: String,
    },
}
