//! Asks the game engine whether it would load the carried items of an imported save.
//!
//! The engine loads a character's items only when the item records it rebuilds are byte for byte
//! the saved ones; one record that differs leaves the player without any item. That rule lives in
//! the engine, so the answer comes from the engine's own `check-save --items`, which runs the
//! same load a game does, and never from a second implementation of the rule here.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use realm_platform::process::isolate_from_console;
use serde_json::{Value, json};
use tokio::process::Command;

/// Reading the game's data takes the engine a second or two.
const CHECK_TIMEOUT: Duration = Duration::from_secs(60);
/// The line of the engine's output that carries the answer.
const REPORT_PREFIX: &str = "items ";

/// What the engine said about a save's carried items.
#[derive(Debug, PartialEq, Eq)]
enum Report {
    /// The list is read and every record is kept: the player joins with the items.
    Loads,
    /// The list is read, `records` records long, and the engine keeps none of them.
    Refused { records: usize },
    /// The item section cannot be read at all.
    Unreadable,
}

fn parse_report(output: &str) -> Option<Report> {
    let line = output
        .lines()
        .find_map(|line| line.strip_prefix(REPORT_PREFIX))?;
    if line.trim() == "unreadable" {
        return Some(Report::Unreadable);
    }
    let (records, loads) = line.trim().split_once(" loads=")?;
    let records = records.strip_prefix("records=")?.parse().ok()?;
    match loads {
        "true" => Some(Report::Loads),
        "false" => Some(Report::Refused { records }),
        _ => None,
    }
}

/// Why no answer was had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unchecked {
    NoGameFolder,
    NoEngine,
    Failed,
}

impl Unchecked {
    fn reason(self) -> &'static str {
        match self {
            Self::NoGameFolder => "no_game_folder",
            Self::NoEngine => "no_engine",
            Self::Failed => "check_failed",
        }
    }
}

async fn ask_engine(engine: &Path, game_dir: &Path, save: &[u8]) -> Result<Report, Unchecked> {
    // Not a bare name that would be looked up on PATH: the engine is the one beside the program.
    if engine.components().count() > 1 && !engine.is_file() {
        return Err(Unchecked::NoEngine);
    }
    let folder = tempfile::tempdir().map_err(|error| {
        tracing::warn!(%error, "no folder for the item check of an imported save");
        Unchecked::Failed
    })?;
    let file = folder.path().join("save.d2s");
    tokio::fs::write(&file, save).await.map_err(|error| {
        tracing::warn!(%error, "cannot write the save for the item check");
        Unchecked::Failed
    })?;
    let mut command = Command::new(engine);
    isolate_from_console(command.as_std_mut());
    command
        .args(["check-save", "--items", "--data-dir"])
        .arg(game_dir)
        .arg(&file)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        // The engine's progress lines are of no use here.
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(CHECK_TIMEOUT, command.output())
        .await
        .map_err(|_| {
            tracing::warn!("the item check of an imported save took too long");
            Unchecked::Failed
        })?
        .map_err(|error| {
            tracing::warn!(%error, "cannot run the engine for the item check");
            Unchecked::Failed
        })?;
    // A save the engine refuses before it reads the items ends without the report.
    parse_report(&String::from_utf8_lossy(&output.stdout)).ok_or_else(|| {
        tracing::warn!(status = %output.status, "the engine gave no answer on the items of an imported save");
        Unchecked::Failed
    })
}

/// The warnings of an import about the carried items of `save`, none when the engine would load
/// them. `game_dir` and `engine` are the folder and program the game workers use.
pub(super) async fn warnings(game_dir: Option<&Path>, engine: &Path, save: &[u8]) -> Vec<Value> {
    let Some(game_dir) = game_dir else {
        return vec![unchecked(Unchecked::NoGameFolder)];
    };
    match ask_engine(engine, game_dir, save).await {
        Ok(Report::Loads) => Vec::new(),
        Ok(Report::Refused { records }) => {
            vec![json!({ "code": "items_not_loadable", "records": records })]
        }
        Ok(Report::Unreadable) => vec![json!({ "code": "items_unreadable" })],
        Err(reason) => vec![unchecked(reason)],
    }
}

fn unchecked(reason: Unchecked) -> Value {
    json!({ "code": "items_unchecked", "reason": reason.reason() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engines_report_is_read() {
        let noise = "PKLib MPQ header detected\n";
        assert_eq!(
            parse_report(&format!("{noise}items records=44 loads=true\n")),
            Some(Report::Loads)
        );
        assert_eq!(
            parse_report("items records=102 loads=false\n"),
            Some(Report::Refused { records: 102 })
        );
        assert_eq!(parse_report("items unreadable\n"), Some(Report::Unreadable));
        for garbled in [
            "",
            "items",
            "items records=x loads=true",
            "items records=1 loads=maybe",
        ] {
            assert_eq!(parse_report(garbled), None, "{garbled:?}");
        }
    }

    #[tokio::test]
    async fn without_a_game_folder_or_engine_the_items_are_reported_unchecked() {
        let missing = Path::new("no/such/engine");
        assert_eq!(
            warnings(None, missing, b"").await,
            [json!({ "code": "items_unchecked", "reason": "no_game_folder" })]
        );
        assert_eq!(
            warnings(Some(Path::new("game")), missing, b"").await,
            [json!({ "code": "items_unchecked", "reason": "no_engine" })]
        );
    }

    /// The engine built by `tools/build_engine.py` and the game folder of the engine's own tests.
    fn engine_and_game() -> (std::path::PathBuf, std::path::PathBuf) {
        let engine = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/engine/bin")
            .join(format!("d2-server{}", std::env::consts::EXE_SUFFIX));
        let game = std::env::var_os("D2_SERVER_TEST_DATA")
            .expect("D2_SERVER_TEST_DATA names a Diablo II 1.14d folder");
        (engine, game.into())
    }

    /// The ladder sorceress with one bit of her item list changed, found with the engine's own
    /// check: at the first item, the engine still reads the list but keeps none of it (the kind
    /// of fault a save maker leaves, as a missing picture-variant bit) or cannot read it.
    fn with_item_bit_flipped(at: usize, bit: u8) -> Vec<u8> {
        let mut save = super::super::tests::sorceress();
        let first_item = save.windows(2).position(|pair| pair == b"JM").unwrap();
        save[first_item + at] ^= 1 << bit;
        realm_save::sealed(save)
    }

    #[tokio::test]
    #[ignore = "requires D2_SERVER_TEST_DATA and the engine built by tools/build_engine.py"]
    async fn the_engine_tells_whether_the_items_of_a_save_load() {
        let (engine, game) = engine_and_game();
        let ask = |save: Vec<u8>| {
            let (engine, game) = (engine.clone(), game.clone());
            async move { warnings(Some(&game), &engine, &save).await }
        };
        // A save a game wrote.
        assert_eq!(
            ask(super::super::tests::sorceress()).await,
            Vec::<Value>::new()
        );
        // Still read, but the engine would not write it back as it is.
        assert_eq!(
            ask(with_item_bit_flipped(22, 3)).await,
            [json!({ "code": "items_not_loadable", "records": 44 })]
        );
        // Not readable as items at all.
        assert_eq!(
            ask(with_item_bit_flipped(4, 0)).await,
            [json!({ "code": "items_unreadable" })]
        );
        // The engine refuses a save whose checksum is wrong before it looks at the items.
        let mut damaged = super::super::tests::sorceress();
        *damaged.last_mut().unwrap() ^= 1;
        assert_eq!(
            ask(damaged).await,
            [json!({ "code": "items_unchecked", "reason": "check_failed" })]
        );
    }
}
