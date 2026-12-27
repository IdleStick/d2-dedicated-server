# Temporary tests behind phase9-gameplay-checks.md

`zz_gameplay_checks.rs` is a test module for the engine checkout (`target/engine/src/d2-server`, with our patch). It is not part of the engine or the patch.

To run (Git Bash, from the project root):

```sh
E=target/engine/src/d2-server
cp docs/research/phase9-tools/zz_gameplay_checks.rs $E/crates/d2-server-game/src/
printf '\n#[cfg(test)]\n#[path = "../zz_gameplay_checks.rs"]\nmod zz_gameplay_checks;\n' >> $E/crates/d2-server-game/src/world/mod.rs
cd $E
D2_SERVER_TEST_DATA='D:\Diablo II' cargo test --release -p d2-server-game --lib zz_keys -- --ignored --nocapture
# also: zz_gamble, zz_craft, zz_craft_mods (zz_dump_tables is not in this file)
```

Afterwards remove the copied file and the added lines from `world/mod.rs` (`git -C target/engine/src/d2-server diff` shows them), so that they do not end up in the engine patch.
