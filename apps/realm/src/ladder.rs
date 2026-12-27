//! The ladder boards, and the search for one character on them.
//!
//! What the client asks and draws is taken from its own code (Redivivus, `ChatDlg.cpp`,
//! `ToMCP.cpp`).

use std::sync::Arc;
use std::time::Duration;

use realm_bnet::mcp::{LadderRow, ServerMessage, ladder_table};
use realm_domain::{CharacterMode, Edition};
use realm_persistence::{LadderEntry, LadderRepository, PersistenceError};
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::log_failure;

/// The rows the client asks for at a time.
const PAGE: usize = 16;
/// The rows of the client's board for all classes, and of the board of one class.
const OVERALL_ROWS: u32 = 1000;
const CLASS_ROWS: u32 = 200;
/// The first filter of each group; a group is the board for all classes and then one per class.
const CLASSIC_HARDCORE: u8 = 0x00;
const CLASSIC_SOFTCORE: u8 = 0x09;
const EXPANSION_HARDCORE: u8 = 0x13;
const EXPANSION_SOFTCORE: u8 = 0x1b;
const GROUPS: [(u8, Edition, CharacterMode); 4] = [
    (CLASSIC_HARDCORE, Edition::Classic, CharacterMode::Hardcore),
    (CLASSIC_SOFTCORE, Edition::Classic, CharacterMode::Softcore),
    (
        EXPANSION_HARDCORE,
        Edition::Expansion,
        CharacterMode::Hardcore,
    ),
    (
        EXPANSION_SOFTCORE,
        Edition::Expansion,
        CharacterMode::Softcore,
    ),
];
const CLASSES: u8 = 7;
const FILTERS: usize = EXPANSION_SOFTCORE as usize + CLASSES as usize + 1;
/// How long a board is answered from memory, so that asking again costs the database nothing.
const FRESH_FOR: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Board {
    edition: Edition,
    mode: CharacterMode,
    /// `None`: all classes.
    class: Option<u8>,
}

fn board(filter: u8) -> Option<Board> {
    GROUPS.iter().find_map(|&(first, edition, mode)| {
        let tab = filter.checked_sub(first).filter(|&tab| tab <= CLASSES)?;
        Some(Board {
            edition,
            mode,
            class: tab.checked_sub(1),
        })
    })
}

type Rows = Arc<Vec<LadderEntry>>;

/// The boards read lately, by filter.
pub(crate) struct Ladders([Mutex<Option<(Instant, Rows)>>; FILTERS]);

impl Default for Ladders {
    fn default() -> Self {
        Self(std::array::from_fn(|_| Mutex::new(None)))
    }
}

impl Ladders {
    async fn rows<S: LadderRepository>(
        &self,
        store: &S,
        filter: u8,
        board: Board,
    ) -> Result<Rows, PersistenceError> {
        // Held over the query: those who ask meanwhile wait for its answer.
        let mut slot = self.0[usize::from(filter)].lock().await;
        if let Some((read, rows)) = slot.as_ref()
            && read.elapsed() < FRESH_FOR
        {
            return Ok(Arc::clone(rows));
        }
        let limit = if board.class.is_some() {
            CLASS_ROWS
        } else {
            OVERALL_ROWS
        };
        let rows = store
            .ladder(board.edition, board.mode, board.class, limit)
            .await?;
        let rows = Arc::new(rows);
        *slot = Some((Instant::now(), Arc::clone(&rows)));
        Ok(rows)
    }

    /// The rows of a board from `first`. `None` when there are none: any reply without rows makes
    /// the client say that a player is not on the ladder, and without one its board stays empty.
    pub(crate) async fn page<S: LadderRepository>(
        &self,
        store: &S,
        filter: u8,
        first: u16,
    ) -> Option<ServerMessage> {
        let board = board(filter)?;
        let rows = self
            .rows(store, filter, board)
            .await
            .map_err(|error| log_failure(&error))
            .ok()?;
        reply(filter, board, &rows, first.into())
    }

    /// The page of the overall board that holds the named character, or the answer that it is
    /// not on the ladder.
    pub(crate) async fn search<S: LadderRepository>(
        &self,
        store: &S,
        hardcore: bool,
        expansion: bool,
        name: &str,
    ) -> Option<ServerMessage> {
        let filter = match (expansion, hardcore) {
            (false, true) => CLASSIC_HARDCORE,
            (false, false) => CLASSIC_SOFTCORE,
            (true, true) => EXPANSION_HARDCORE,
            (true, false) => EXPANSION_SOFTCORE,
        };
        let board = board(filter)?;
        let rows = self
            .rows(store, filter, board)
            .await
            .map_err(|error| log_failure(&error))
            .ok()?;
        let found = rows
            .iter()
            .position(|entry| entry.name.eq_ignore_ascii_case(name));
        let not_there = ServerMessage::Ladder {
            filter,
            total: 0,
            offset: 0,
            data: Vec::new(),
        };
        match found {
            Some(rank) => reply(filter, board, &rows, rank - rank % PAGE),
            None => Some(not_there),
        }
    }
}

/// One page in one piece, which is far below what the client buffers.
fn reply(filter: u8, board: Board, rows: &[LadderEntry], first: usize) -> Option<ServerMessage> {
    let page: Vec<_> = rows
        .iter()
        .skip(first)
        .take(PAGE)
        .map(|entry| LadderRow {
            name: &entry.name,
            class: entry.class,
            level: entry.level,
            experience: entry.experience,
            title_progression: entry.title_progression,
            hardcore: board.mode == CharacterMode::Hardcore,
            expansion: board.edition == Edition::Expansion,
            died: entry.dead,
        })
        .collect();
    if page.is_empty() {
        return None;
    }
    let data = ladder_table(u32::try_from(first).ok()?, &page);
    Some(ServerMessage::Ladder {
        filter,
        total: u16::try_from(data.len()).ok()?,
        offset: 0,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A board of twenty, whatever is asked for.
    struct Twenty;

    impl LadderRepository for Twenty {
        async fn ladder(
            &self,
            _: Edition,
            _: CharacterMode,
            _: Option<u8>,
            _: u32,
        ) -> Result<Vec<LadderEntry>, PersistenceError> {
            let entry = |rank: u32| LadderEntry {
                name: format!("Hero{rank}"),
                class: 0,
                level: 1,
                experience: 100 - rank,
                dead: false,
                title_progression: 0,
            };
            Ok((0..20).map(entry).collect())
        }
    }

    /// The total size and the first rank of a reply.
    fn shape(reply: Option<ServerMessage>) -> Option<(u16, Option<u8>)> {
        match reply? {
            ServerMessage::Ladder { total, data, .. } => Some((total, data.first().copied())),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn only_a_failed_search_is_answered_without_rows() {
        let ladders = Ladders::default();
        let filter = EXPANSION_SOFTCORE;
        let second = ladders.page(&Twenty, filter, 16).await;
        assert_eq!(shape(second), Some((12 + 4 * 28, Some(16))));
        assert_eq!(shape(ladders.page(&Twenty, filter, 32).await), None);
        let found = ladders.search(&Twenty, false, true, "hero17").await;
        assert_eq!(shape(found), Some((12 + 4 * 28, Some(16))));
        let missing = ladders.search(&Twenty, false, true, "Nobody").await;
        assert_eq!(shape(missing), Some((0, None)));
    }

    #[test]
    fn every_filter_of_the_client_names_one_board() {
        let boards: Vec<_> = (0..=u8::MAX).filter_map(board).collect();
        assert_eq!(boards.len(), GROUPS.len() * usize::from(CLASSES + 1));
        for gap in [0x08, 0x11, 0x12, 0x23] {
            assert_eq!(board(gap), None);
        }
        let expected = Board {
            edition: Edition::Expansion,
            mode: CharacterMode::Hardcore,
            class: Some(6),
        };
        assert_eq!(board(0x1a), Some(expected));
    }
}
