use std::net::Ipv6Addr;
use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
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
    /// Launch an isolated local Ollama process with explicit engine settings and a loopback HUD
    Launch(LaunchArgs),
    /// Launch the interactive fighter-jet Terminal HUD (TUI)
    Tui(TuiArgs),
    /// Run an automated reproducible benchmark suite against Ollama
    Bench(BenchArgs),
    /// Run independent prompts with prefix reuse, writing JSON in input order
    Batch(BatchArgs),
    /// Calibrate batch concurrency with a warmup and 24 synthetic requests
    Tune(TuneArgs),
    /// Run, resume or export a controlled local Research Lab experiment
    Lab(crate::lab::LabArgs),
    /// Inspect a recorded telemetry JSON file (e.g. demo/demo.json)
    ReplayInfo {
        /// Path to the recorded JSON telemetry file
        path: PathBuf,
    },
}

#[derive(Debug, Clone, Args)]
pub struct ServeArgs {
    /// Base HTTP port (tries up to 20 consecutive ports; 0 selects a free port)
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
pub struct LaunchArgs {
    /// Persistent experiment and flight directory (engine logs stay temporary)
    #[arg(long)]
    pub lab_dir: Option<PathBuf>,
    /// Ollama executable (uses PATH by default)
    #[arg(long, default_value = "ollama")]
    pub ollama_bin: PathBuf,
    /// Existing local model directory (defaults to ~/.ollama/models)
    #[arg(long, env = "OLLAMA_MODELS")]
    pub models: Option<PathBuf>,
    /// Model slots for the new Ollama instance. More slots require more memory
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(1..=8))]
    pub parallel: u8,
    /// Request experimental ngram-simple drafts on compatible llama-server builds
    #[arg(long)]
    pub speculative: bool,
    /// HUD port (default selects a free loopback port)
    #[arg(long, default_value_t = 0)]
    pub port: u16,
    /// Open the HUD in a browser
    #[arg(long)]
    pub open: bool,
}

#[derive(Debug, Clone, Args)]
pub struct TuiArgs {
    /// Attach to an existing ollama-hud server URL (e.g. http://192.168.1.5:8765)
    #[arg(long, conflicts_with_all = ["replay", "record"])]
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

    /// Interface language (change at runtime with L)
    #[arg(long, value_enum, default_value_t = TuiLanguage::En)]
    pub lang: TuiLanguage,

    /// Initial panel layout (cycle at runtime with Tab)
    #[arg(long, value_enum, default_value_t = TuiView::Cockpit)]
    pub view: TuiView,

    /// Record standalone telemetry to this JSON file (R saves or starts another recording)
    #[arg(long, conflicts_with = "replay")]
    pub record: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum TuiLanguage {
    En,
    Zh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum TuiView {
    Cockpit,
    Focus,
    FlightLog,
    Drafts,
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

    /// Matching local server.log. Auto-detected only for the default loopback endpoint
    #[arg(long, env = "OLLAMA_LOG")]
    pub log: Option<PathBuf>,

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

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum, serde::Deserialize, serde::Serialize,
)]
#[serde(rename_all = "lowercase")]
pub enum BatchOrder {
    /// Group long shared prefixes to help Ollama reuse prompt evaluations
    #[default]
    Prefix,
    /// Send prompts in the original order (baseline)
    Input,
}

#[derive(Debug, Clone, Args)]
pub struct BatchArgs {
    /// Ollama API base URL
    #[arg(long, env = "OLLAMA_HOST", default_value = "127.0.0.1:11434")]
    pub ollama: String,

    /// Matching local server.log. Concurrent windows remain unattributed
    #[arg(long, env = "OLLAMA_LOG")]
    pub log: Option<PathBuf>,

    /// Installed Ollama model
    #[arg(short, long)]
    pub model: String,

    /// UTF-8 JSON array of 1–64 prompt strings (up to 8 MiB)
    #[arg(short, long)]
    pub input: PathBuf,

    /// Scheduling policy (output is always in input order)
    #[arg(long, value_enum, default_value_t = BatchOrder::Prefix)]
    pub order: BatchOrder,

    /// Maximum in-flight generations. Ollama must also support parallel requests
    #[arg(long, default_value_t = 1)]
    pub parallel: usize,

    /// Reuse the same answer within this batch for byte-identical prompts (requires --seed)
    #[arg(long, requires = "seed")]
    pub merge_duplicates: bool,

    /// Per-prompt output limit, 1–8192
    #[arg(long, default_value_t = 256)]
    pub max_tokens: u32,

    /// Override the context window for all items
    #[arg(long)]
    pub ctx: Option<u32>,

    /// Set the same sampling seed on each request for comparisons
    #[arg(long)]
    pub seed: Option<i32>,

    /// Thinking mode
    #[arg(long, value_enum, default_value_t = ThinkMode::Auto)]
    pub think: ThinkMode,
}

#[derive(Debug, Clone, Args)]
pub struct TuneArgs {
    /// Ollama API base URL
    #[arg(long, env = "OLLAMA_HOST", default_value = "127.0.0.1:11434")]
    pub ollama: String,
    /// Model for all probes
    #[arg(short, long)]
    pub model: String,
    /// Override the context window
    #[arg(long)]
    pub ctx: Option<u32>,
    /// Thinking mode for the probes
    #[arg(long, value_enum, default_value_t = ThinkMode::Auto)]
    pub think: ThinkMode,
}

pub fn parse_ollama_host(raw: &str) -> Result<String> {
    let raw = raw.trim();
    let (scheme, endpoint, has_scheme) = raw
        .split_once("://")
        .map_or(("http", raw, false), |(scheme, endpoint)| {
            (scheme, endpoint, true)
        });
    ensure!(
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"),
        "Ollama URL must use HTTP or HTTPS"
    );
    ensure!(!endpoint.is_empty(), "Ollama URL needs a host");

    let authority_end = endpoint.find(['/', '?', '#']).unwrap_or(endpoint.len());
    let (authority, suffix) = endpoint.split_at(authority_end);
    ensure!(!authority.is_empty(), "Ollama URL needs a host");
    let authority = if authority.parse::<Ipv6Addr>().is_ok() {
        format!("[{authority}]")
    } else {
        authority.to_string()
    };
    ensure!(
        !authority.contains('\\') && !authority.ends_with(':'),
        "Invalid Ollama URL authority"
    );
    let mut parsed = reqwest::Url::parse(&format!("{scheme}://{authority}{suffix}"))
        .context("Invalid Ollama URL")?;
    ensure!(
        parsed.username().is_empty() && parsed.password().is_none(),
        "Ollama URL cannot contain credentials"
    );
    ensure!(
        parsed.query().is_none() && parsed.fragment().is_none(),
        "Ollama URL cannot contain a query or fragment"
    );
    match parsed.host_str() {
        Some("0.0.0.0") => parsed.set_host(Some("127.0.0.1"))?,
        Some("[::]") => parsed.set_host(Some("[::1]"))?,
        _ => {}
    }
    let explicit_port = if authority.starts_with('[') {
        authority.contains("]:")
    } else {
        authority.contains(':')
    };
    if !has_scheme && !explicit_port {
        parsed.set_port(Some(11434)).expect("HTTP URL has a host");
    }
    Ok(parsed.as_str().trim_end_matches('/').to_string())
}

pub fn normalize_ollama_host(raw: &str) -> String {
    parse_ollama_host(raw).unwrap_or_else(|_| "http://127.0.0.1:11434".to_string())
}

pub fn default_log_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local).join("Ollama").join("server.log");
        }
        PathBuf::from(r"C:\Users\Default\AppData\Local\Ollama\server.log")
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = dirs::home_dir() {
            return home.join(".ollama").join("logs").join("server.log");
        }
        PathBuf::from("/tmp/ollama-server.log")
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
    fn launch_is_opt_in_and_separate_from_regular_serving() {
        let Some(Command::Launch(args)) = Cli::try_parse_from(["hud", "launch"]).unwrap().command
        else {
            panic!("expected launch");
        };
        assert!(!args.speculative);
        assert_eq!(args.parallel, 1);
        assert!(!args.open);
        assert!(Cli::try_parse_from(["hud", "launch", "--parallel", "9"]).is_err());
        assert!(Cli::try_parse_from(["hud", "launch", "--parallel", "0"]).is_err());
        assert!(Cli::try_parse_from(["hud", "launch", "--lan"]).is_err());
        assert!(Cli::try_parse_from(["hud", "serve", "--speculative"]).is_err());
    }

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
        assert_eq!(normalize_ollama_host("::"), "http://[::1]:11434");
        assert_eq!(normalize_ollama_host("localhost:80"), "http://localhost");
        assert_eq!(
            normalize_ollama_host("https://llm.local/ollama/"),
            "https://llm.local/ollama"
        );
        assert!(parse_ollama_host("ftp://localhost:11434").is_err());
        assert!(parse_ollama_host("http://localhost/api?test=1").is_err());
    }
}
