use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

#[derive(Debug, Parser)]
#[command(
    name = "ollama-hud",
    version,
    about = "Fighter-jet HUD telemetry engine, web cockpit, terminal HUD (TUI), flight recorder & benchmark CLI for local Ollama LLMs"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,

    #[command(flatten)]
    pub serve: ServeArgs,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Start the real-time telemetry engine and web HUD server (default)
    Serve(ServeArgs),
    /// Launch the interactive fighter-jet Terminal HUD (TUI)
    Tui(TuiArgs),
    /// Run an automated reproducible benchmark suite against Ollama
    Bench(BenchArgs),
    /// Inspect a recorded telemetry JSON file (e.g. demo/demo.json)
    ReplayInfo {
        /// Path to the recorded JSON telemetry file
        path: PathBuf,
    },
}

#[derive(Debug, Clone, Args)]
pub struct ServeArgs {
    /// Base HTTP port (scans up to +20 if occupied)
    #[arg(long, env = "COCKPIT_PORT", default_value_t = 8765)]
    pub port: u16,

    /// Expose on LAN (0.0.0.0) with access-key cookie auth and QR pairing
    #[arg(long, env = "COCKPIT_LAN")]
    pub lan: bool,

    /// Automatically open the web HUD in the default browser
    #[arg(long)]
    pub open: bool,

    /// Ollama API base URL
    #[arg(long, env = "OLLAMA_HOST", default_value = "127.0.0.1:11434")]
    pub ollama: String,

    /// Override Ollama server.log path (auto-detected per OS when omitted)
    #[arg(long, env = "OLLAMA_LOG")]
    pub log: Option<PathBuf>,

    /// Directory for persistent flight logs and .cockpit-key
    #[arg(long, env = "COCKPIT_DATA_DIR")]
    pub data_dir: Option<PathBuf>,

    /// SSE broadcast interval in milliseconds
    #[arg(long, default_value_t = 250)]
    pub push_ms: u64,

    /// Start black-box recording immediately and write sanitized JSON on exit
    #[arg(long)]
    pub record: Option<PathBuf>,

    /// Replay a recorded telemetry JSON file instead of live polling
    #[arg(long)]
    pub replay: Option<PathBuf>,

    /// Playback speed multiplier when using --replay
    #[arg(long, default_value_t = 1.0)]
    pub replay_speed: f64,

    /// Override path to index.html (defaults to adjacent index.html or embedded copy)
    #[arg(long)]
    pub ui_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Args)]
pub struct TuiArgs {
    /// Attach to an existing ollama-hud server URL (e.g. http://192.168.1.5:8765)
    #[arg(long)]
    pub url: Option<String>,

    /// LAN access key when attaching to a remote --lan server
    #[arg(long, env = "COCKPIT_KEY")]
    pub key: Option<String>,

    /// Replay a recorded telemetry JSON file directly in the Terminal HUD
    #[arg(long)]
    pub replay: Option<PathBuf>,

    /// Playback speed multiplier when using --replay
    #[arg(long, default_value_t = 1.0)]
    pub replay_speed: f64,

    /// Ollama API base URL (used when running standalone local TUI)
    #[arg(long, env = "OLLAMA_HOST", default_value = "127.0.0.1:11434")]
    pub ollama: String,

    /// Override Ollama server.log path (used when running standalone local TUI)
    #[arg(long, env = "OLLAMA_LOG")]
    pub log: Option<PathBuf>,

    /// Target TUI refresh rate in FPS
    #[arg(long, default_value_t = 10)]
    pub fps: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ThinkMode {
    Off,
    On,
    Auto,
}

#[derive(Debug, Clone, Args)]
pub struct BenchArgs {
    /// Ollama API base URL
    #[arg(long, env = "OLLAMA_HOST", default_value = "127.0.0.1:11434")]
    pub ollama: String,

    /// Model name to benchmark (auto-selects loaded or first installed model if omitted)
    #[arg(short, long)]
    pub model: Option<String>,

    /// Comma-separated presets: sprint, cruise, prefill, code
    #[arg(long, default_value = "sprint,cruise,prefill,code")]
    pub presets: String,

    /// Custom prompt (overrides --presets)
    #[arg(long)]
    pub prompt: Option<String>,

    /// Number of repetitions per preset
    #[arg(short, long, default_value_t = 1)]
    pub repeat: usize,

    /// Unload model before each run to measure cold-start load time
    #[arg(long)]
    pub cold: bool,

    /// Override num_predict max tokens
    #[arg(long)]
    pub max_tokens: Option<u32>,

    /// Override num_ctx context window size
    #[arg(long)]
    pub ctx: Option<u32>,

    /// Thinking mode (off, on, auto)
    #[arg(long, value_enum, default_value_t = ThinkMode::Off)]
    pub think: ThinkMode,

    /// Save structured benchmark report as JSON
    #[arg(long)]
    pub json: Option<PathBuf>,

    /// Save benchmark results as CSV
    #[arg(long)]
    pub csv: Option<PathBuf>,
}

pub fn normalize_ollama_host(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if !s.starts_with("http://") && !s.starts_with("https://") {
        s = format!("http://{s}");
    }
    if let Ok(mut parsed) = reqwest::Url::parse(&s) {
        if let Some(host) = parsed.host_str()
            && (host == "0.0.0.0" || host == "[::]" || host == "::")
        {
            let _ = parsed.set_host(Some("127.0.0.1"));
        }
        if parsed.port().is_none() {
            let _ = parsed.set_port(Some(11434));
        }
        parsed.origin().ascii_serialization()
    } else {
        "http://127.0.0.1:11434".to_string()
    }
}

pub fn default_log_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local).join("Ollama").join("server.log");
        }
        return PathBuf::from(r"C:\Users\Default\AppData\Local\Ollama\server.log");
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = dirs::home_dir() {
            return home.join(".ollama").join("logs").join("server.log");
        }
        return PathBuf::from("/tmp/ollama-server.log");
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(home) = dirs::home_dir() {
            let user_log = home.join(".ollama").join("logs").join("server.log");
            if user_log.exists() {
                return user_log;
            }
        }
        let candidates = [
            PathBuf::from("/var/log/ollama/server.log"),
            PathBuf::from("/tmp/ollama.log"),
        ];
        for c in candidates {
            if c.exists() {
                return c;
            }
        }
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("/tmp"))
            .join(".ollama")
            .join("logs")
            .join("server.log")
    }
}

pub fn default_data_dir() -> PathBuf {
    if let Some(dir) = dirs::data_local_dir() {
        return dir.join("ollama-hud");
    }
    PathBuf::from(".")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_ollama_hosts() {
        assert_eq!(
            normalize_ollama_host("127.0.0.1:11434"),
            "http://127.0.0.1:11434"
        );
        assert_eq!(normalize_ollama_host("0.0.0.0"), "http://127.0.0.1:11434");
        assert_eq!(
            normalize_ollama_host("http://192.168.1.9:11434/"),
            "http://192.168.1.9:11434"
        );
        assert_eq!(
            normalize_ollama_host("https://llm.local:8443"),
            "https://llm.local:8443"
        );
    }
}
