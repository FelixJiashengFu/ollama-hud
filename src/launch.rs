//! Own the lifetime of an optional, loopback-only inference engine. Never
//! restart or send lifecycle requests to the user's existing Ollama server.
use std::fs::File;
use std::net::TcpListener;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use ollama_hud::cli::{LaunchArgs, ServeArgs};
use tokio::process::{Child, Command};
use tokio::time::{sleep, timeout};

const LOG_LIMIT: u64 = 64 * 1024 * 1024;

// Never truncate a user-supplied log. The guard owns a separate write
// handle to the exact file created in our private TempDir. Append-mode
// writers continue at the new EOF even if they were already open.
fn private_log(path: &std::path::Path) -> Result<(File, File)> {
    let owner = File::create_new(path)?;
    let writer = File::options().append(true).open(path)?;
    Ok((owner, writer))
}

fn trim_private_log(owner: &File) -> Result<Option<u64>> {
    let size = owner.metadata()?.len();
    if size >= LOG_LIMIT {
        owner.set_len(0)?;
        tracing::info!("Private log limit reached. Restarting the observation window.");
        return Ok(Some(size));
    }
    Ok(None)
}

pub(super) async fn guard_log(owner: File, state: &ollama_hud::state::AppState) -> Result<()> {
    loop {
        sleep(Duration::from_secs(5)).await;
        if owner.metadata()?.len() < LOG_LIMIT {
            continue;
        }
        let mut inner = state.inner.write().expect("state lock");
        let live: Vec<_> = inner
            .runners
            .values()
            .filter(|r| r.pid != 0)
            .map(|r| (r.pid, r.port))
            .collect();
        // Drain at most one normal read chunk. A lagging or ambiguous tail
        // loses attribution until fresh startup evidence arrives.
        inner.log_parser.poll_file(&state.log_path);
        if let Some(size) = trim_private_log(&owner)? {
            inner.log_parser.reset_private_window(size, &live);
        }
    }
}

pub async fn run(args: LaunchArgs) -> Result<()> {
    let models = args
        .models
        .or_else(|| dirs::home_dir().map(|p| p.join(".ollama/models")))
        .context("pass --models pointing at an installed Ollama model directory")?;
    ensure!(
        models.join("manifests").is_dir() || models.join("manifests-v2").is_dir(),
        "no model manifests found under {}",
        models.display()
    );
    let dir = tempfile::Builder::new().prefix("ollama-hud-").tempdir()?;
    let path = dir.path().join("server.log");
    let (log_owner, log) = private_log(&path)?;
    let addr = TcpListener::bind(("127.0.0.1", 0))?.local_addr()?;
    let mut command = Command::new(&args.ollama_bin);
    command
        .arg("serve")
        .env("OLLAMA_HOST", addr.to_string())
        .env("OLLAMA_MODELS", models.canonicalize()?)
        .env("OLLAMA_NUM_PARALLEL", args.parallel.to_string())
        .env("OLLAMA_NO_CLOUD", "1")
        .env("OLLAMA_NOPRUNE", "1")
        .env("HOME", dir.path())
        .env("USERPROFILE", dir.path())
        .env_remove("LLAMA_ARG_SPEC_TYPE")
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .kill_on_drop(true);
    if args.speculative {
        command.env("LLAMA_ARG_SPEC_TYPE", "ngram-simple");
        println!(
            "Experimental ngram-simple requested. Check Layer & cache allocation for runner confirmation."
        );
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("cannot start {}", args.ollama_bin.display()))?;
    #[cfg(windows)]
    let _private_job = ollama_hud::windows_job::contain(&child)?;
    let base = format!("http://{addr}");
    println!("Ollama · {base} · {} slot(s) · local only", args.parallel);
    let startup = tokio::select! {
        // Match the isolated Lab start allowance on machines with slow
        // backend discovery. Ctrl+C and premature child exit still win.
        outcome = timeout(Duration::from_secs(160), ready(&mut child,&base)) => outcome.context("Ollama startup timed out")?,
        signal = super::shutdown_signal() => { signal?; return Ok(()); },
    };
    startup?;
    let owner_pid = child
        .id()
        .context("private Ollama exited before the HUD started")?;
    // Explicit profile directories (including Desktop's) keep the same
    // prompt-free flights when switching between attach and launch. The
    // private Ollama log, home and transient keys always stay temporary.
    let data_dir = args
        .lab_dir
        .clone()
        .unwrap_or_else(|| dir.path().to_owned());
    let lab = ollama_hud::lab::Lab::with_runtime(
        args.lab_dir
            .unwrap_or_else(ollama_hud::cli::default_data_dir),
        base.clone(),
        args.ollama_bin.canonicalize().ok(),
        Some(models.canonicalize()?),
    );
    let hud = super::run_serve_with_lab(
        ServeArgs {
            port: args.port,
            open: args.open,
            lan: false,
            ollama: base,
            log: Some(path),
            data_dir: Some(data_dir),
            push_ms: 250,
            record: None,
            replay: None,
            replay_speed: 1.0,
            ui_file: None,
        },
        Some((lab, log_owner, owner_pid)),
    );
    // Ctrl+C can reach the server and the HUD together. Give the HTTP listener
    // a chance to finish a graceful shutdown if the child wins that race.
    tokio::pin!(hud);
    tokio::select! {
        result = &mut hud => {
            stop(&mut child).await?;
            result
        },
        status = child.wait() => {
            if let Ok(result) = timeout(Duration::from_millis(500),hud).await {
                return result;
            }
            bail!("Ollama exited ({})",status?)
        }
    }
}

#[cfg(test)]
#[test]
fn private_log_reset_keeps_child_append_positions_and_ignores_existing_files() {
    use std::io::Write;
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("server.log");
    let (owner, mut writer) = private_log(&path).unwrap();
    let mut other = writer.try_clone().unwrap();
    writer.write_all(b"first\n").unwrap();
    assert_eq!(trim_private_log(&owner).unwrap(), None);
    assert!(private_log(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"first\n");
    owner.set_len(LOG_LIMIT).unwrap();
    other.write_all(b"old\n").unwrap();
    assert_eq!(trim_private_log(&owner).unwrap(), Some(LOG_LIMIT + 4));
    assert_eq!(owner.metadata().unwrap().len(), 0);
    writer.write_all(b"A\n").unwrap();
    other.write_all(b"B\n").unwrap();
    assert_eq!(std::fs::read(path).unwrap(), b"A\nB\n");
}

async fn stop(child: &mut Child) -> Result<()> {
    if child.try_wait()?.is_some() {
        return Ok(());
    }
    if let Some(id) = child.id() {
        // Let Ollama close its own runners before removing the temporary log.
        // The unreaped child holds the PID until wait() completes.
        #[cfg(unix)]
        let _ = Command::new("/bin/kill")
            .arg("-TERM")
            .arg(id.to_string())
            .stderr(Stdio::null())
            .status()
            .await;
        #[cfg(windows)]
        let _ = Command::new("taskkill.exe")
            .args(["/T", "/F", "/PID"])
            .arg(id.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }
    if timeout(Duration::from_secs(5), child.wait()).await.is_err() {
        child.kill().await?;
    }
    Ok(())
}

async fn ready(child: &mut Child, base: &str) -> Result<()> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build()?;
    loop {
        if let Some(status) = child.try_wait()? {
            bail!("Ollama stopped during startup ({status})");
        }
        if let Ok(response) = client.get(format!("{base}/api/version")).send().await
            && response.status().is_success()
            && let Ok(version) = response.json::<serde_json::Value>().await
            && version["version"].is_string()
            && child.try_wait()?.is_none()
        {
            return Ok(());
        }
        sleep(Duration::from_millis(200)).await;
    }
}
