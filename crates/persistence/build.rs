fn main() {
    // `sqlx::migrate!` embeds the files at compile time; without this a newly added migration
    // would not trigger a rebuild.
    println!("cargo:rerun-if-changed=migrations");
}
