//! Discover installed software and local, digest-pinned models. Never download here.
use super::{
    config::{Config, safe_name},
    fingerprint, sensors, tasks,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use std::{env, fs};
use tokio::process::Command;

#[derive(Clone)]
pub struct Catalog {
    pub ollama: PathBuf,
    pub server: Option<PathBuf>,
    pub models_dir: PathBuf,
    pub model_info: Vec<Value>,
    pub hardware: Value,
    pub ollama_version: String,
    pub backend_version: Option<String>,
    pub features: Vec<String>,
}

pub fn program(name: &str) -> Option<PathBuf> {
    let filename = format!("{name}{}", env::consts::EXE_SUFFIX);
    let mut candidates = Vec::new();
    if let Some(v) = env::var_os("PATH") {
        candidates.extend(
            env::split_paths(&v)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(&filename)),
        );
    }
    if let Some(d) = dirs::data_local_dir() {
        candidates.push(d.join("Programs/Ollama").join(&filename));
    }
    for root in [
        "/Applications/Ollama.app/Contents/Resources",
        "/usr/local/bin",
        "/usr/bin",
    ] {
        candidates.push(PathBuf::from(root).join(&filename));
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .and_then(|p| p.canonicalize().ok())
}

fn bundled(ollama: &Path) -> Option<PathBuf> {
    let parent = ollama.parent()?;
    for root in [
        "lib/ollama",
        "../lib/ollama",
        "../Resources",
        "",
        "/usr/lib/ollama",
        "/usr/local/lib/ollama",
    ] {
        let p = parent
            .join(root)
            .join(format!("llama-server{}", env::consts::EXE_SUFFIX));
        if p.is_file() {
            return p.canonicalize().ok();
        }
    }
    None
}

pub fn local_command(path: &Path) -> Command {
    let mut c = Command::new(path);
    #[cfg(windows)]
    c.creation_flags(0x08000000);
    c.kill_on_drop(true).stdin(Stdio::null());
    c
}

async fn inspect(exe: &Path, flag: &str) -> Option<String> {
    let out = tokio::time::timeout(
        Duration::from_secs(12),
        local_command(exe).arg(flag).output(),
    )
    .await
    .ok()?
    .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    ))
}

pub fn local_blob(base: &Path, tag: &str) -> Option<PathBuf> {
    if !safe_name(tag) {
        return None;
    }
    let (path, version) = tag.rsplit_once(':').unwrap_or((tag, "latest"));
    let path = if path.contains('/') {
        path.to_string()
    } else {
        format!("library/{path}")
    };
    let manifest = base
        .join("manifests/registry.ollama.ai")
        .join(path)
        .join(version);
    if fs::metadata(&manifest).ok()?.len() > 1024 * 1024 {
        return None;
    }
    let layers: Value = serde_json::from_slice(&fs::read(manifest).ok()?).ok()?;
    let all = layers["layers"].as_array()?;
    if all.iter().any(|l| {
        matches!(
            l["mediaType"].as_str(),
            Some("application/vnd.ollama.image.adapter" | "application/vnd.ollama.image.projector")
        )
    }) {
        return None;
    }
    let layer = all
        .iter()
        .find(|l| l["mediaType"] == "application/vnd.ollama.image.model")?;
    let id = layer["digest"].as_str()?.strip_prefix("sha256:")?;
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let blobs = base.join("blobs").canonicalize().ok()?;
    let path = blobs.join(format!("sha256-{id}")).canonicalize().ok()?;
    if !path.starts_with(blobs)
        || !path.is_file()
        || fs::metadata(&path).ok()?.len() != layer["size"].as_u64()?
    {
        return None;
    }
    Some(path)
}

fn features(help: &str, energy: bool) -> Vec<String> {
    let mut names = vec!["ctx", "parallel", "cache", "keep_alive"];
    for (name, pattern) in [
        ("speculative", "ngram-simple"),
        ("load_mode", "--load-mode"),
        ("batch", "--batch-size"),
        ("threads", "--threads "),
        ("gpu_layers", "--gpu-layers"),
        ("kv", "--cache-type-v"),
        ("flash", "--flash-attn"),
        ("ngram_n", "--spec-ngram-simple-size-n"),
        ("ngram_m", "--spec-ngram-simple-size-m"),
        ("ngram_hits", "--spec-ngram-simple-min-hits"),
    ] {
        if help.contains(pattern) {
            names.push(name);
        }
    }
    if [
        "--offline",
        "--metrics",
        "--no-webui",
        "--spec-type",
        "--cache-type-k",
        "--cache-type-v",
    ]
    .iter()
    .all(|k| help.contains(k))
    {
        names.push("direct");
    }
    if names.contains(&"speculative") {
        names.push("trace");
    }
    if energy {
        names.push("energy");
    }
    names.into_iter().map(String::from).collect()
}

pub fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(240))
        .build()?)
}

impl Catalog {
    pub async fn discover(
        base: &str,
        restrict: Option<&[String]>,
        binary: Option<&Path>,
        library: Option<&Path>,
    ) -> Result<Self> {
        let url = reqwest::Url::parse(base)?;
        ensure!(
            url.host_str().is_some_and(|host| host
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
                || host.eq_ignore_ascii_case("localhost")),
            "Research Lab requires a local Ollama endpoint"
        );
        let ollama = binary
            .map(Path::to_owned)
            .or_else(|| program("ollama"))
            .context("Ollama executable not found")?;
        let server = bundled(&ollama);
        let models_dir = library
            .map(Path::to_owned)
            .or_else(|| env::var_os("OLLAMA_MODELS").map(PathBuf::from))
            .or_else(|| dirs::home_dir().map(|p| p.join(".ollama/models")))
            .context("No local model directory")?;
        ensure!(
            models_dir.join("manifests").is_dir() || models_dir.join("manifests-v2").is_dir(),
            "Set OLLAMA_MODELS to the installed model library"
        );
        let http = client()?;
        let version: Value = http
            .get(format!("{base}/api/version"))
            .timeout(Duration::from_secs(6))
            .send()
            .await
            .context("Start local Ollama to inspect models")?
            .error_for_status()?
            .json()
            .await?;
        let ollama_version = version["version"]
            .as_str()
            .context("Missing Ollama version")?
            .to_string();
        let tags: Value = http
            .get(format!("{base}/api/tags"))
            .timeout(Duration::from_secs(10))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let (help, backend_version) = if let Some(exe) = server.as_deref() {
            let (h, v) = tokio::join!(inspect(exe, "--help"), inspect(exe, "--version"));
            (
                h.unwrap_or_default(),
                v.and_then(|t| {
                    t.lines()
                        .find(|l| l.contains("version:"))
                        .map(|l| l.trim().chars().take(100).collect())
                }),
            )
        } else {
            (String::new(), None)
        };
        let hardware = sensors::hardware().await;
        let features = features(&help, hardware["power_available"] == true);
        let mut model_info = vec![];
        for t in tags["models"]
            .as_array()
            .context("Invalid model list")?
            .iter()
            .take(512)
        {
            let Some(name) = t["name"].as_str().filter(|n| safe_name(n)) else {
                continue;
            };
            if restrict.is_some_and(|models| !models.iter().any(|m| m == name)) {
                continue;
            }
            if !t["remote_host"].is_null()
                || !t["remote_model"].is_null()
                || t["size"].as_u64().unwrap_or(0) < 1_000_000
            {
                continue;
            }
            let Ok(r) = http
                .post(format!("{base}/api/show"))
                .timeout(Duration::from_secs(15))
                .json(&json!({"model":name}))
                .send()
                .await
            else {
                continue;
            };
            let Ok(s) = r.json::<Value>().await else {
                continue;
            };
            if !s["remote_host"].is_null() || !s["remote_model"].is_null() {
                continue;
            }
            let info = &s["model_info"];
            let family = info["general.architecture"]
                .as_str()
                .or_else(|| t.pointer("/details/family")?.as_str());
            let caps = s["capabilities"].as_array();
            let template = s["template"].as_str();
            let thinking_policy = if !caps.is_some_and(|a| a.iter().any(|v| v == "thinking")) {
                "not_declared"
            } else if template.is_some_and(|t| t.contains("not $.Think")) {
                "template_toggle"
            } else if template.is_some_and(|t| t.contains("<|im_start|>assistant\n<think>")) {
                "fixed_thinking_prefix"
            } else {
                "requested_only"
            };
            let ctx = family
                .and_then(|f| info.get(format!("{f}.context_length")))
                .unwrap_or(&t["details"]["context_length"]);
            let blob = local_blob(&models_dir, name);
            let direct =
                family == Some("qwen3") && blob.is_some() && features.iter().any(|x| x == "direct");
            // On Windows, an mmap-backed CUDA model can retain almost the
            // whole file in the host working set as well as its GPU buffers.
            let native_load_mode = direct.then(|| {
                if cfg!(windows) && features.iter().any(|x| x == "load_mode") {
                    "none"
                } else {
                    "auto"
                }
            });
            let digest = t["digest"].as_str().unwrap_or("");
            let local =
                !digest.is_empty() && caps.is_some_and(|c| c.iter().any(|v| v == "completion"));
            // Only dense GQA with explicitly reported per-head K and V dimensions.
            let kv_bytes_per_token = family
                .filter(|f| matches!(*f, "qwen3" | "llama" | "qwen2"))
                .and_then(|f| {
                    let n = |k: &str| info[format!("{f}.{k}")].as_u64();
                    let width =
                        n("attention.key_length")?.checked_add(n("attention.value_length")?)?;
                    n("block_count")?
                        .checked_mul(n("attention.head_count_kv")?)?
                        .checked_mul(width)?
                        .checked_mul(2)
                });
            model_info.push(json!({
                "name":name,
                "size_bytes":t["size"],
                "digest":digest,
                "architecture":family,
                "quantization":t["details"]["quantization_level"],
                "parameters":info["general.parameter_count"],
                "block_count":family.and_then(|f|info.get(format!("{f}.block_count"))),
                "context_length":ctx,
                "thinking":caps.map(|c|c.iter().any(|v|v=="thinking")),
                "local":local,
                "direct":direct,
                "native_load_mode":native_load_mode,
                "kv_f16_bytes_per_token":kv_bytes_per_token,
                "template_digest":template.map(|t|fingerprint(t.as_bytes())),
                "thinking_policy":thinking_policy,
                "weight_digest":blob.as_deref().and_then(Path::file_name)
                    .and_then(|n|n.to_str()).and_then(|s|s.strip_prefix("sha256-"))
            }));
        }
        Ok(Self {
            ollama,
            server,
            models_dir,
            model_info,
            hardware,
            ollama_version,
            backend_version,
            features,
        })
    }

    pub fn capabilities(&self) -> Value {
        json!({"enabled":true,"reason":null,"models":self.model_info,"hardware":self.hardware,"ollama_version":self.ollama_version,
            "backend_version":self.backend_version,"features":self.features,"tasks":tasks::catalog()})
    }

    pub fn check(&self, c: &Config) -> Result<()> {
        c.validate()?;
        let supports = |s: &str| self.features.iter().any(|f| f == s);
        for m in &c.models {
            let model = self.model(m)?;
            ensure!(
                model["local"] == true,
                "Requires an installed completion model"
            );
            ensure!(
                c.backend != "llama-server" || model["direct"] == true,
                "Direct mode requires the bundled server and a local dense Qwen3 text model"
            );
            ensure!(
                c.contexts.iter().all(|n| model["context_length"]
                    .as_u64()
                    .is_none_or(|limit| u64::from(*n) <= limit)),
                "Requested context exceeds model limit"
            );
        }
        for (feature, needed) in [
            ("speculative", c.speculative || c.mode == "ab"),
            ("kv", c.kv != "f16"),
            ("flash", c.flash != "auto"),
            ("gpu_layers", c.gpu_layers >= 0),
            ("threads", c.threads > 0),
            ("batch", c.batch != 512),
            ("ngram_n", c.ngram_n != 12),
            ("ngram_m", c.ngram_m != 48),
            ("ngram_hits", c.ngram_hits != 1),
            ("energy", c.mode == "tune" && c.objective == "energy"),
        ] {
            ensure!(
                !needed || supports(feature),
                "Feature unavailable: {feature}"
            );
        }
        Ok(())
    }
    pub fn model(&self, name: &str) -> Result<&Value> {
        self.model_info
            .iter()
            .find(|v| v["name"] == name)
            .context("Selected model is not installed locally or cannot be inspected")
    }
    pub fn matches(&self, experiment: &Value) -> Result<()> {
        ensure!(
            experiment["hardware"]["fingerprint"] == self.hardware["fingerprint"]
                && experiment["ollama_version"] == self.ollama_version
                && experiment["hardware"]["driver"] == self.hardware["driver"]
                && experiment["hardware"]["os"] == self.hardware["os"]
                && experiment["features"] == json!(self.features)
                && experiment["backend_version"] == json!(self.backend_version)
                && experiment["hud_version"] == env!("CARGO_PKG_VERSION"),
            "Environment changed. Clone this study to start a new series"
        );
        for model in &self.model_info {
            ensure!(
                experiment["model_info"]
                    .as_array()
                    .is_some_and(|list| list.iter().any(|old| old["name"] == model["name"]
                        && old["digest"] == model["digest"]
                        && old["weight_digest"] == model["weight_digest"])),
                "Model digest changed. Start a new study"
            );
        }
        let c: Config = serde_json::from_value(experiment["config"].clone())?;
        let fixtures = Value::Array(tasks::select(&c.workloads));
        ensure!(
            experiment["tasks"] == fixtures
                && experiment["task_hash"] == fingerprint(fixtures.to_string().as_bytes()),
            "Task definitions changed. Clone the study"
        );
        if c.mode == "tune"
            && let Some(profiles) = experiment.get("tuning_configs")
        {
            ensure!(
                *profiles
                    == json!(super::tuning::candidates(
                        &c,
                        self.model(&c.models[0])?,
                        &self.features
                    )),
                "Tuning plan changed. Start a new experiment"
            );
        }
        Ok(())
    }
}
