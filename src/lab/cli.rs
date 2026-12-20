use super::{Config, Lab, export};
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde_json::{Value, json};
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;

#[derive(Debug, Clone, Args)]
#[command(group(clap::ArgGroup::new("operation").required(true).args(["config","resume","export","catalog"])))]
pub struct LabArgs {
    /// JSON config, or an exported v1 experiment to rerun as a fresh study
    #[arg(long)]
    pub config: Option<PathBuf>,
    /// Continue a paused or interrupted run in this data directory
    #[arg(long)]
    pub resume: Option<String>,
    /// Inspect a study without starting inference
    #[arg(long)]
    pub export: Option<String>,
    /// Print local capabilities and synthetic workloads
    #[arg(long)]
    pub catalog: bool,
    /// Save JSON to a new file instead of stdout
    #[arg(long)]
    pub output: Option<PathBuf>,
    /// Also export a new CSV file
    #[arg(long, conflicts_with = "catalog")]
    pub csv: Option<PathBuf>,
    #[arg(long, env = "COCKPIT_DATA_DIR")]
    pub data_dir: Option<PathBuf>,
    /// Read this installed model library via a private catalog instead of the running server
    #[arg(long, conflicts_with = "export")]
    pub models: Option<PathBuf>,
    #[arg(long, env = "OLLAMA_HOST", default_value = "127.0.0.1:11434")]
    pub ollama: String,
}

pub async fn run_cli(mut args: LabArgs) -> Result<()> {
    for file in [&args.output, &args.csv].into_iter().flatten() {
        ensure!(!file.try_exists()?, "Choose a new export filename");
    }
    ensure!(
        args.output.is_none() || args.output != args.csv,
        "Use different JSON and CSV files"
    );
    let root = args
        .data_dir
        .take()
        .unwrap_or_else(crate::cli::default_data_dir);
    let shutdown = crate::shutdown_signal();
    tokio::pin!(shutdown);
    let mut inventory = None;
    let lab = if let Some(dir) = args.models.take() {
        let models = dir.canonicalize().context("Invalid model library")?;
        // Register before starting the first private child. Dropping a boot
        // future also drops its owned process group and temporary directory.
        let engine = tokio::select! {
            biased;
            signal = &mut shutdown => { signal?; return Ok(()); }
            result = super::isolate::Isolate::inventory(&models) => result?,
        };
        let url = engine.url.clone();
        inventory = Some(engine);
        Lab::with_runtime(root, url, None, Some(models))
    } else {
        Lab::new(root, crate::cli::parse_ollama_host(&args.ollama)?)
    };
    let measuring = args.config.is_some() || args.resume.is_some();
    let action = execute(args, lab.clone());
    tokio::pin!(action);
    // Poll once before dispatch, including in the --ollama case. Signals
    // received later must checkpoint the active job before we drop its host.
    let result = tokio::select! {
        biased;
        signal = &mut shutdown => {
            if measuring && lab.has_jobs() {
                lab.cancel_all();
                action.await
            } else {
                signal.map_err(Into::into)
            }
        }
        result = &mut action => result,
    };
    if let Some(mut engine) = inventory {
        engine.stop().await;
    }
    result
}

async fn execute(args: LabArgs, lab: std::sync::Arc<Lab>) -> Result<()> {
    let result = if args.catalog {
        lab.capabilities().await
    } else {
        let id = if let Some(id) = &args.export {
            id.clone()
        } else {
            let header = if let Some(id) = &args.resume {
                lab.action(id, &json!({"action":"resume"}))?
            } else {
                let path = args.config.context("Specify --config")?;
                ensure!(
                    std::fs::metadata(&path)?.len() <= 64 * 1024 * 1024,
                    "Config file too large"
                );
                let value: Value = serde_json::from_slice(&std::fs::read(path)?)?;
                let c: Config =
                    serde_json::from_value(value.get("config").unwrap_or(&value).clone())?;
                lab.submit(&c)?
            };
            let id = header["id"]
                .as_str()
                .context("Missing study ID")?
                .to_string();
            eprintln!("Study {id} · Ctrl+C to checkpoint and pause");
            let mut last = None;
            loop {
                let status = lab.store.header(&id)?;
                let stage = json!([
                    status["status"],
                    status["progress"]["done"],
                    status["progress"]["total"],
                    status["progress"]["stage"],
                    status["progress"]["current_model"],
                    status["progress"]["arm"]
                ]);
                if last.as_ref() != Some(&stage) {
                    eprintln!("{stage}");
                    last = Some(stage);
                }
                if status["status"] != "queued" && status["status"] != "running" {
                    break;
                }
                if !lab.owned(&id) {
                    let saved = lab.store.header(&id)?;
                    ensure!(
                        saved["status"] != "running" && saved["status"] != "queued",
                        "Study {id}: final checkpoint could not be saved"
                    );
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            }
            id
        };
        lab.store.detail(&id)?
    };
    if let Some(file) = args.output {
        serde_json::to_writer(File::create_new(file)?, &result)?;
    } else {
        serde_json::to_writer(std::io::stdout().lock(), &result)?;
        println!();
    }
    if let Some(file) = args.csv {
        File::create_new(file)?.write_all(export::csv(&result).as_bytes())?;
    }
    if !args.catalog && args.export.is_none() {
        if result["status"] == "paused" {
            eprintln!(
                "Checkpoint saved. Resume in the same data directory with --resume {}",
                result["id"].as_str().unwrap_or_default()
            );
            return Ok(());
        }
        ensure!(
            result["status"] == "completed",
            "Study {}: {}",
            result["status"],
            result["error"]
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::cli::{Cli, Command};
    use clap::Parser;
    #[test]
    fn alternate_library_is_local_and_export_does_not_start_an_engine() {
        let Some(Command::Lab(args)) =
            Cli::try_parse_from(["hud", "lab", "--models", "local models", "--catalog"])
                .unwrap()
                .command
        else {
            panic!("missing Lab command")
        };
        assert_eq!(args.models.unwrap(), std::path::Path::new("local models"));
        assert!(Cli::try_parse_from(["hud", "lab", "--models", "a", "--export", "b"]).is_err());
    }
    #[tokio::test]
    async fn rejects_an_empty_model_directory_before_spawning() {
        let dir = tempfile::tempdir().unwrap();
        let err = super::super::isolate::Isolate::inventory(dir.path())
            .await
            .err()
            .unwrap();
        assert!(err.to_string().contains("manifests"));
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }
}
