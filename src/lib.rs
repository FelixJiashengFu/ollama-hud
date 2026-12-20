pub mod auth;
pub mod batch;
pub mod bench;
pub mod cli;
pub mod drafts;
pub mod energy;
mod generate;
pub mod lab;
pub mod log_parser;
pub mod metrics;
pub mod models;
pub mod playback;
mod proxy;
pub mod recorder;
pub mod request;
pub mod server;
pub mod state;
pub mod storage;
pub mod telemetry;
pub mod tui;
pub mod tune;
#[cfg(windows)]
pub mod windows_job;

/// Termination signals shared by the server and the private CLI engines.
/// The caller must poll this before spawning a process in a separate group.
pub async fn shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate())?;
        let mut hangup = signal(SignalKind::hangup())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = terminate.recv() => Ok(()),
            _ = hangup.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await
}
