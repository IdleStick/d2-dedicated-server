//! What the programs that install, start and run the Windows service agree on.

/// The name the installer registers the service under.
pub const SERVICE_NAME: &str = "Sanctuary";

/// Passed by whoever starts the service on purpose. Windows passes nothing when it starts it
/// itself, at boot or after a crash, which is how "Start with Windows" can be off while the
/// service stays registered to start: the service may not change its own configuration. The
/// installer (packaging/windows/sanctuary.iss) repeats this value.
pub const START_ARGUMENT: &str = "now";
