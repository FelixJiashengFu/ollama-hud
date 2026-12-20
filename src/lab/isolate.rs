//! Own only our private loopback process tree, including on cancellation.
use super::{
    Config,
    catalog::{Catalog, local_blob, local_command, program},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::process::{Child, Command};

pub struct Isolate {
    #[cfg(windows)]
    _job: std::os::windows::io::OwnedHandle,
    child: Child,
    _temp: tempfile::TempDir,
    log: PathBuf,
    pub url: String,
    pub port: u16,
    pub startup_ms: f64,
}

impl Drop for Isolate {
    fn drop(&mut self) {
        #[cfg(unix)]
        if matches!(self.child.try_wait(), Ok(None))
            && let Some(id) = self.child.id()
        {
            // SAFETY: this child was made leader of its own process group
            // below. Its PID cannot be reused until it has been reaped.
            unsafe {
                libc::kill(-(id as i32), libc::SIGTERM);
            }
        }
        let _ = self.child.start_kill();
    }
}

fn direct_command(
    catalog: &Catalog,
    c: &Config,
    model: &Value,
    ctx: u32,
    on: bool,
    port: u16,
) -> Result<Command> {
    let exe = catalog
        .server
        .as_deref()
        .context("Bundled llama-server not found")?;
    let blob = local_blob(
        &catalog.models_dir,
        model["name"].as_str().unwrap_or_default(),
    )
    .context("No verified local GGUF path")?;
    ensure!(
        blob.file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix("sha256-"))
            == model["weight_digest"].as_str(),
        "Model weight changed"
    );
    let mut cmd = local_command(exe);
    cmd.args([
        "--offline",
        "--host",
        "127.0.0.1",
        "--no-webui",
        "--metrics",
        "--port",
    ])
    .arg(port.to_string())
    .arg("--model")
    .arg(blob)
    .args([
        "--log-verbosity",
        "4",
        "--no-log-prefix",
        "--no-log-timestamps",
    ])
    .arg("-c")
    .arg((ctx * c.parallel as u32).to_string())
    .arg("-np")
    .arg(c.parallel.to_string())
    .arg("-b")
    .arg(c.batch.to_string())
    .arg("-ub")
    .arg(c.batch.min(512).to_string())
    .arg("-ngl")
    .arg(if c.gpu_layers < 0 {
        "auto".to_string()
    } else {
        c.gpu_layers.to_string()
    })
    .args([
        "--flash-attn",
        &c.flash,
        "--cache-type-k",
        &c.kv,
        "--cache-type-v",
        &c.kv,
    ])
    .args(["--spec-type", if on { "ngram-simple" } else { "none" }]);
    if model["native_load_mode"] == "none" {
        cmd.args(["--load-mode", "none"]);
    }
    if on {
        cmd.arg("--spec-ngram-simple-size-n")
            .arg(c.ngram_n.to_string())
            .arg("--spec-ngram-simple-size-m")
            .arg(c.ngram_m.to_string())
            .arg("--spec-ngram-simple-min-hits")
            .arg(c.ngram_hits.to_string());
    }
    if c.threads != 0 {
        cmd.arg("-t").arg(c.threads.to_string());
    }
    // Ollama installs the CUDA plugin in its own subdirectory on Windows.
    #[cfg(windows)]
    if catalog.hardware["vram_mib"].is_number()
        && let Some(lib) = exe.parent()
    {
        let driver = catalog.hardware["driver"]
            .as_str()
            .and_then(|v| v.split('.').next()?.parse::<u32>().ok())
            .unwrap_or_default();
        let prefer = if driver >= 580 {
            ["cuda_v13", "cuda_v12"]
        } else {
            ["cuda_v12", "cuda_v13"]
        };
        for dir in prefer.map(|d| lib.join(d)) {
            let dll = dir.join("ggml-cuda.dll");
            if dll.is_file() {
                let mut paths = vec![dir, lib.to_owned()];
                if let Some(v) = std::env::var_os("PATH") {
                    paths.extend(std::env::split_paths(&v));
                }
                cmd.env("PATH", std::env::join_paths(paths)?)
                    .env("GGML_BACKEND_PATH", dll);
                break;
            }
        }
    }
    Ok(cmd)
}

fn clean_environment(cmd: &mut Command, home: &Path) {
    // Do not inherit settings that could silently bias a control arm or
    // redirect catalog requests. Leave the parent environment unchanged.
    for (name, _) in std::env::vars_os() {
        let key = name.to_string_lossy().to_ascii_uppercase();
        if key.starts_with("OLLAMA_") || key.starts_with("LLAMA_") {
            cmd.env_remove(name);
        }
    }
    cmd.env("HOME", home).env("USERPROFILE", home);
}

fn configure_ollama(cmd: &mut Command, models: &Path, port: u16) {
    cmd.arg("serve")
        .env("OLLAMA_HOST", format!("127.0.0.1:{port}"))
        .env("OLLAMA_MODELS", models)
        .env("OLLAMA_NO_CLOUD", "1")
        .env("OLLAMA_NOPRUNE", "1")
        .env("OLLAMA_MAX_LOADED_MODELS", "1");
}

impl Isolate {
    #[cfg(test)]
    pub(super) fn log_path(&self) -> PathBuf {
        self.log.clone()
    }

    /// The CLI can inspect a separate, explicitly selected local model store
    /// without changing the user's running service or relying on its tags.
    pub(super) async fn inventory(models: &Path) -> Result<Self> {
        ensure!(
            models.join("manifests").is_dir() || models.join("manifests-v2").is_dir(),
            "Choose an existing Ollama model library containing manifests"
        );
        let exe = program("ollama").context("Ollama executable not found")?;
        let mut cmd = local_command(&exe);
        let temp = tempfile::Builder::new().prefix("hud-catalog-").tempdir()?;
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        clean_environment(&mut cmd, temp.path());
        configure_ollama(&mut cmd, models, listener.local_addr()?.port());
        let client = super::catalog::client()?;
        Self::boot(cmd, temp, listener, false, &client, None, None).await
    }

    pub async fn start(
        catalog: &Catalog,
        c: &Config,
        model: &Value,
        ctx: u32,
        on: bool,
        client: &reqwest::Client,
        sensors: &super::sensors::Sensors,
    ) -> Result<Self> {
        let temp = tempfile::Builder::new().prefix("hud-lab-").tempdir()?;
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let native = c.backend == "llama-server";
        let mut cmd = if native {
            direct_command(catalog, c, model, ctx, on, port)?
        } else {
            local_command(&catalog.ollama)
        };
        clean_environment(&mut cmd, temp.path());
        cmd.env(
            "LLAMA_ARG_CACHE_RAM",
            if c.cache == "warm" { "128" } else { "0" },
        );
        if c.trace {
            cmd.env("LLAMA_TRACE", "1");
        }
        if !native {
            configure_ollama(&mut cmd, &catalog.models_dir, port);
            cmd.env("OLLAMA_NUM_PARALLEL", c.parallel.to_string())
                .env("OLLAMA_KV_CACHE_TYPE", &c.kv)
                .env("LLAMA_ARG_ENDPOINT_METRICS", "1")
                .env(
                    "LLAMA_ARG_SPEC_TYPE",
                    if on { "ngram-simple" } else { "none" },
                );
            if c.flash != "auto" {
                cmd.env(
                    "OLLAMA_FLASH_ATTENTION",
                    if c.flash == "on" { "1" } else { "0" },
                );
            }
        }
        let mut backend = Self::boot(
            cmd,
            temp,
            listener,
            native,
            client,
            Some(sensors),
            (!native).then_some(catalog.ollama_version.as_str()),
        )
        .await?;
        if !native {
            let lookup = Instant::now();
            let tags: Value = client
                .get(format!("{}/api/tags", backend.url))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            ensure!(
                tags["models"].as_array().is_some_and(|list| list
                    .iter()
                    .any(|m| m["name"] == model["name"]
                        && m["digest"] == model["digest"]
                        && m["remote_host"].is_null())),
                "Isolated model digest mismatch"
            );
            backend.startup_ms += lookup.elapsed().as_secs_f64() * 1000.;
        }
        Ok(backend)
    }

    async fn boot(
        mut cmd: Command,
        temp: tempfile::TempDir,
        listener: TcpListener,
        native: bool,
        client: &reqwest::Client,
        sensors: Option<&super::sensors::Sensors>,
        expected_version: Option<&str>,
    ) -> Result<Self> {
        let port = listener.local_addr()?.port();
        let log = temp.path().join("runner.log");
        let file = File::create_new(&log)?;
        cmd.stdout(Stdio::from(file.try_clone()?))
            .stderr(Stdio::from(file));
        #[cfg(unix)]
        cmd.process_group(0);
        drop(listener);
        let started = Instant::now();
        let child = cmd
            .spawn()
            .context("Unable to launch a local study engine")?;
        if let Some(sensors) = sensors {
            sensors.watch_loader(child.id().context("No private runner process")?, native);
        }
        let mut backend = Self {
            #[cfg(windows)]
            _job: crate::windows_job::contain(&child)?,
            child,
            _temp: temp,
            log,
            url: format!("http://127.0.0.1:{port}"),
            port,
            startup_ms: 0.,
        };
        let route = if native { "/health" } else { "/api/version" };
        loop {
            backend.alive()?;
            ensure!(
                started.elapsed().as_secs() < 160,
                "Private engine startup timeout"
            );
            if let Ok(r) = client
                .get(format!("{}{route}", backend.url))
                .timeout(Duration::from_secs(2))
                .send()
                .await
                && r.status().is_success()
                && let Ok(v) = r.json::<Value>().await
                && ((native && v["status"] == "ok") || (!native && v["version"].is_string()))
            {
                if let Some(expected) = expected_version {
                    ensure!(
                        v["version"] == expected,
                        "Isolated Ollama version differs from attached server"
                    );
                }
                break;
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        backend.alive()?;
        backend.startup_ms = started.elapsed().as_secs_f64() * 1000.;
        Ok(backend)
    }

    pub fn alive(&mut self) -> Result<()> {
        if let Some(e) = self.child.try_wait()? {
            bail!("Private engine exited ({e})");
        }
        ensure!(
            self.offset()? < 128 * 1024 * 1024,
            "Private log budget reached"
        );
        Ok(())
    }
    pub fn offset(&self) -> Result<u64> {
        Ok(fs::metadata(&self.log)?.len())
    }
    pub fn slice(&self, offset: u64) -> Result<String> {
        let mut file = File::open(&self.log)?;
        let len = file.metadata()?.len();
        ensure!(
            len >= offset && len - offset <= 2 * 1024 * 1024,
            "Unexpected private log size or rotation"
        );
        file.seek(SeekFrom::Start(offset))?;
        let mut bytes = vec![0; (len - offset) as usize];
        file.read_exact(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
    pub fn runner_pid(&self, native: bool) -> Option<u32> {
        let root = self.child.id()?;
        if native {
            return Some(root);
        }
        let mut sys = System::new();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing(),
        );
        let mut pids = sys.processes().values().filter(|p| {
            p.parent().is_some_and(|p| p.as_u32() == root)
                && p.name()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .contains("llama-server")
        });
        let pid = pids.next()?.pid().as_u32();
        pids.next().is_none().then_some(pid)
    }

    pub async fn finish(&mut self, client: &reqwest::Client, model: &Value, native: bool) {
        if !native && self.child.try_wait().is_ok_and(|s| s.is_none()) {
            let _ = client
                .post(format!("{}/api/generate", self.url))
                .json(&serde_json::json!({"model":model["name"],"keep_alive":0,"stream":false}))
                .timeout(Duration::from_secs(8))
                .send()
                .await;
        }
        self.stop().await
    }
    pub(super) async fn stop(&mut self) {
        #[cfg(unix)]
        if let Some(id) = self.child.id() {
            // SAFETY: as in Drop, this is the unreaped, owned process group.
            unsafe {
                libc::kill(-(id as i32), libc::SIGTERM);
            }
        }
        #[cfg(windows)]
        let _ = self.child.start_kill();
        let _ = tokio::time::timeout(Duration::from_secs(3), self.child.wait()).await;
    }
}
