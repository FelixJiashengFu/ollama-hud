//! Local-only experiment management, isolated inference and evidence analysis.
pub mod analysis;
pub(crate) mod api;
mod catalog;
mod cli;
mod combine;
mod config;
mod evidence;
mod export;
mod isolate;
mod legacy;
mod manager;
mod runtime;
mod schedule;
mod sensors;
pub(crate) mod store;
pub mod tuning;
mod wire;
pub use cli::{LabArgs, run_cli};
pub use manager::Lab;
pub mod quality;
#[cfg(test)]
mod smoke;
mod tasks;

pub use config::Config;

fn fingerprint(bytes: &[u8]) -> String {
    use ring::digest::{SHA256, digest};
    use std::fmt::Write;
    let mut hex = String::with_capacity(64);
    for b in digest(&SHA256, bytes).as_ref() {
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
