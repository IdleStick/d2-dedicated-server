//! Compiles the release key of `packaging/update.pub` in, when the owner has made one.

use std::path::Path;

const KEY_FILE: &str = "../../packaging/update.pub";

fn main() {
    // The folder, so that the key's appearance is noticed too: a missing file cannot be watched.
    println!("cargo::rerun-if-changed=../../packaging");
    let Ok(text) = std::fs::read_to_string(Path::new(KEY_FILE)) else {
        return;
    };
    println!("cargo::rustc-env=SANCTUARY_UPDATE_KEY={}", text.trim());
}
