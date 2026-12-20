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
    let log = File::create(&path)?;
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
    let base = format!("http://{addr}");
    println!("Ollama · {base} · {} slot(s) · local only", args.parallel);
    let startup = tokio::select! {
        outcome = timeout(Duration::from_secs(60), ready(&mut child,&base)) => outcome.context("Ollama startup timed out")?,
        signal = super::shutdown_signal() => { signal?; return Ok(()); },
    };
    startup?;
    let hud = super::run_serve(ServeArgs {
        port: args.port,
        open: args.open,
        lan: false,
        ollama: base,
        log: Some(path),
        data_dir: Some(dir.path().to_owned()),
        push_ms: 250,
        record: None,
        replay: None,
        replay_speed: 1.0,
        ui_file: None,
    });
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
