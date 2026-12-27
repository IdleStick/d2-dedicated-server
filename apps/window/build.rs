//! Puts the icon into the Windows executable.

fn main() -> std::io::Result<()> {
    println!("cargo::rerun-if-changed=icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        winresource::WindowsResource::new()
            .set_icon("icon.ico")
            .set("ProductName", "Sanctuary")
            .set("FileDescription", "Sanctuary")
            .compile()?;
    }
    Ok(())
}
