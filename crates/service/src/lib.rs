//! What the program and its roles share: the role context, logging and health.

mod app;
mod causes;
mod health;
mod ports;
mod startup;
mod telemetry;

pub use app::{AppContext, AppError, NotConfigured, Program, Request};
pub use causes::with_causes;
pub use health::serve_health;
pub use ports::{ClosedPorts, ListenError, PublicPort, bind_public, listen};
pub use startup::{StartupError, set_start_with_computer, start_with_computer, starts_by_hand};
pub use telemetry::{TelemetryError, init_logging};
