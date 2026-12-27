use std::io;
use std::path::{Path, PathBuf};

use realm_config::{LogFormat, LoggingConfig};
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::writer::MakeWriterExt;

/// Days of log files that are kept.
const KEPT_LOG_FILES: usize = 14;

#[derive(Debug, thiserror::Error)]
pub enum TelemetryError {
    #[error("invalid logging.filter: {0}")]
    Filter(#[from] tracing_subscriber::filter::ParseError),
    #[error("cannot create the log folder {}: {source}", path.display())]
    Folder { path: PathBuf, source: io::Error },
    #[error("cannot write the log file: {0}")]
    File(#[from] tracing_appender::rolling::InitError),
    #[error("cannot start logging: {0}")]
    Init(Box<dyn std::error::Error + Send + Sync>),
}

/// Logs to stdout and to a file per day in `folder`: the program may run without any console.
pub fn init_logging(config: &LoggingConfig, folder: &Path) -> Result<(), TelemetryError> {
    // The appender looks for old files before it creates the folder, and complains on stderr.
    std::fs::create_dir_all(folder).map_err(|source| TelemetryError::Folder {
        path: folder.to_owned(),
        source,
    })?;
    let file = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("sanctuary")
        .filename_suffix("log")
        .max_log_files(KEPT_LOG_FILES)
        .build(folder)?;
    let builder = tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_new(&config.filter)?)
        // Colour codes would end up in the file.
        .with_ansi(false)
        .with_writer(std::io::stdout.and(file));
    match config.format {
        LogFormat::Json => builder.json().try_init(),
        LogFormat::Pretty => builder.pretty().try_init(),
    }
    .map_err(TelemetryError::Init)
}
