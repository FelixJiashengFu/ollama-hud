mod launch;

use std::path::PathBuf;

use anyhow::{Context, Result};
use chrono::Utc;
use clap::Parser;
use tracing_subscriber::EnvFilter;

use ollama_hud::auth::{lan_addresses, load_or_create_key};
use ollama_hud::batch::run_batch;
use ollama_hud::bench::run_bench;
use ollama_hud::cli::{
    Cli, Command, ServeArgs, default_data_dir, default_log_path, parse_ollama_host,
};
use ollama_hud::recorder::{LoadedRecording, summarize_recording};
use ollama_hud::server::{bind_free_port, serve};
use ollama_hud::shutdown_signal;
use ollama_hud::state::AppState;
use ollama_hud::storage::FlightStore;
use ollama_hud::telemetry::{spawn_live_collectors, spawn_replay_driver};
use ollama_hud::tui::run_tui;

const EMBEDDED_INDEX_HTML: &str = include_str!("../index.html");

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    if !matches!(&cli.command, Some(Command::Tui(_))) {
        tracing_subscriber::fmt()
            .with_env_filter(
                EnvFilter::from_default_env().add_directive("ollama_hud=info".parse()?),
            )
            .with_target(false)
            .with_writer(std::io::stderr)
            .init();
    }
    match cli.command {
        Some(Command::Serve(args)) => run_serve(args).await,
        Some(Command::Launch(args)) => launch::run(args).await,
        None => run_serve(cli.serve).await,
        Some(Command::Tui(args)) => run_tui(args).await,
        Some(Command::Bench(args)) => run_bench(args).await,
        Some(Command::Batch(args)) => run_batch(args).await,
        Some(Command::Tune(args)) => ollama_hud::tune::run_tune(args).await,
        Some(Command::Lab(args)) => ollama_hud::lab::run_cli(args).await,
        Some(Command::ReplayInfo { path }) => {
            let summary = summarize_recording(&path)?;
            println!("{}", serde_json::to_string_pretty(&summary)?);
            Ok(())
        }
    }
}

fn load_ui_html(override_path: Option<&PathBuf>) -> Result<String> {
    if let Some(p) = override_path {
        return std::fs::read_to_string(p)
            .with_context(|| format!("Cannot read panel HTML at {}", p.display()));
    }
    let adjacent = PathBuf::from("index.html");
    if adjacent.exists()
        && let Ok(html) = std::fs::read_to_string(&adjacent)
    {
        return Ok(html);
    }
    Ok(EMBEDDED_INDEX_HTML.to_string())
}

fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/c", "start", "", url])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

async fn run_serve(args: ServeArgs) -> Result<()> {
    run_serve_with_lab(args, None).await
}

async fn run_serve_with_lab(
    args: ServeArgs,
    private: Option<(std::sync::Arc<ollama_hud::lab::Lab>, std::fs::File, u32)>,
) -> Result<()> {
    let recording = args
        .replay
        .as_deref()
        .map(LoadedRecording::from_file)
        .transpose()?;
    let replay_mode = recording.is_some();
    let ollama_url = if replay_mode {
        String::new()
    } else {
        parse_ollama_host(&args.ollama)?
    };
    let ui_html = load_ui_html(args.ui_file.as_ref())?;
    let (listener, port) = bind_free_port(args.lan, args.port).await?;
    let log_path = args.log.unwrap_or_else(default_log_path);
    let use_legacy_key = args.data_dir.is_none() && PathBuf::from(".cockpit-key").exists();
    let data_dir = args.data_dir.unwrap_or_else(default_data_dir);

    let key_path = if use_legacy_key {
        PathBuf::from(".cockpit-key")
    } else {
        data_dir.join(".cockpit-key")
    };
    let access_key = if args.lan {
        load_or_create_key(&key_path)
    } else {
        String::new()
    };

    let flight_store = if replay_mode {
        FlightStore::in_memory()
    } else {
        FlightStore::load(data_dir.join("flights.jsonl"))
    };

    let mut state = AppState::new(
        ollama_url.clone(),
        log_path,
        args.lan,
        access_key,
        ui_html,
        replay_mode,
        flight_store,
    );
    let private_log = if let Some((lab, file, pid)) = private {
        let owned =
            std::sync::Arc::get_mut(&mut state).context("Cannot attach experiment store")?;
        owned.lab = lab;
        owned.private_ollama_pid = Some(pid);
        Some(file)
    } else {
        None
    };

    if let Some(rec_path) = &args.record {
        state
            .inner
            .write()
            .expect("state lock")
            .recorder
            .start(Utc::now().timestamp_millis());
        println!("● 黑匣子录制已开启 -> {}", rec_path.display());
    }

    if let (Some(replay_path), Some(recording)) = (&args.replay, recording) {
        println!(
            "◆ 回放模式 Replay: {} ({} frames, {:.1}s, {}x)",
            replay_path.display(),
            recording.frames.len(),
            recording.duration_ms() as f64 / 1000.0,
            args.replay_speed
        );
        spawn_replay_driver(state.clone(), recording, args.replay_speed, args.push_ms);
    } else {
        spawn_live_collectors(state.clone(), args.push_ms);
    }

    let page_url = format!("http://127.0.0.1:{port}/");
    let source = if replay_mode {
        "离线回放"
    } else {
        &ollama_url
    };

    println!(
        "◆ Ollama 座舱 (Rust v{})  本机: {page_url}  (Ollama: {source})  指标: {page_url}metrics",
        env!("CARGO_PKG_VERSION")
    );
    if args.lan {
        let addrs = lan_addresses();
        if let Some(first) = addrs.first() {
            println!(
                "  手机（同一 Wi-Fi）: http://{first}:{port}/   点右上角「手机」扫码（内置离线二维码）"
            );
        } else {
            println!("  已开启局域网访问，但未检测到 Wi-Fi/有线网卡 IPv4 地址");
        }
    }
    println!("  按 Ctrl+C 停止");

    if args.open {
        open_browser(&page_url);
    }

    let record_on_exit = args.record;
    let state_for_shutdown = state.clone();
    let (finish, finished) = tokio::sync::oneshot::channel();
    let shutdown = async move {
        let result = async {
            shutdown_signal().await?;
            state_for_shutdown.lab.cancel_all();
            println!("\n正在关闭 Ollama 座舱…");
            let _ = tokio::time::timeout(std::time::Duration::from_secs(5), async {
                while state_for_shutdown.lab.has_jobs() {
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            })
            .await;
            if let Some(path) = record_on_exit {
                tokio::task::spawn_blocking(move || {
                    let frames = state_for_shutdown
                        .save_recording(&path)
                        .with_context(|| format!("Cannot save replay to {}", path.display()))?;
                    println!("已保存脱敏回放数据 ({frames} 帧) -> {}", path.display());
                    Ok::<_, anyhow::Error>(())
                })
                .await??;
            }
            Ok::<_, anyhow::Error>(())
        }
        .await;
        let _ = finish.send(result);
    };

    let server = serve(state.clone(), listener, port, shutdown);
    if let Some(file) = private_log {
        tokio::select! {
            result = launch::guard_log(file, &state) => {
                return result.context("Cannot enforce private engine log limit");
            },
            result = server => result?,
        }
    } else {
        server.await?;
    }
    finished.await.context("Server shutdown did not complete")?
}
