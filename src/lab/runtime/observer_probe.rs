//! Compare direct requests on the same warm model with and without the live
//! cockpit collectors, JSON broadcast and recorder. The Lab resource guard
//! stays on both arms. No browser or other inference client is involved.
use super::*;
use crate::lab::{analysis::stats::describe, now, store, tasks};
use crate::{state::AppState, storage::FlightStore, telemetry::spawn_live_collectors};
use std::path::PathBuf;
use tokio::sync::oneshot;
use tokio::time::sleep;

struct Monitor {
    finished: oneshot::Sender<()>,
    job: tokio::task::JoinHandle<Result<Value>>,
}

impl Monitor {
    fn start(s: &Session<'_>) -> Self {
        let (finished, stop) = oneshot::channel();
        let (url, log, port) = (s.engine.url.clone(), s.engine.log_path(), s.runner);
        // A short-lived runtime lets us drop precisely this set of collectors
        // before the control arm, including their subprocess guards.
        let job = tokio::task::spawn_blocking(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            runtime.block_on(async {
                let state = AppState::new(url,log,false,String::new(),String::new(),false,FlightStore::in_memory());
                let mut receiver = state.tx.subscribe();
                state.inner.write().unwrap().recorder.start(chrono::Utc::now().timestamp_millis());
                spawn_live_collectors(state.clone(),250);
                tokio::pin!(stop);
                let mut published = 0;
                loop {
                    tokio::select! {
                        _ = &mut stop => break,
                        snapshot = receiver.recv() => {
                            if snapshot.is_ok() { published += 1; }
                        }
                    }
                }
                let inner = state.inner.read().unwrap();
                let log = &inner.log_parser;
                Ok(json!({"broadcasts":published,"frames":inner.recorder.frame_count(),
                    "tracking":log.draft_status(port),"recent_tasks":log.recent_tasks(port,12).len(),
                    "observed_runner":inner.runners.values().any(|r| r.port == port)}))
            })
        });
        Self { finished, job }
    }

    async fn close(self) -> Result<Value> {
        let _ = self.finished.send(());
        self.job.await?
    }
}

fn paired(a: &Value, b: &Value) -> Value {
    let matched = [
        "workload",
        "digest",
        "prompt_hash",
        "params",
        "load_id",
        "decoded",
        "cached_tokens",
        "prompt_tokens",
        "output_hash",
    ]
    .iter()
    .all(|k| !a[*k].is_null() && a[*k] == b[*k]);
    let monitor = &b["observer"];
    let observed = monitor["tracking"] == "tracking"
        && monitor["observed_runner"] == true
        && ["frames", "broadcasts", "recent_tasks"]
            .iter()
            .all(|k| monitor[*k].as_u64().is_some_and(|n| n > 0));
    let eligible = matched
        && observed
        && [a, b]
            .iter()
            .all(|r| r["status"] == "ok" && r["verified"] == true);
    let delta = |k: &str| Some(b[k].as_f64()? - a[k].as_f64()?);
    json!({"round":a["round"],"workload":a["workload"],"order":a["observer_order"],
        "control_id":a["id"],"monitored_id":b["id"],"matched":matched,"observed":observed,"eligible":eligible,
        "extra_ms":delta("wall_ms"),"extra_ttft_ms":delta("ttft_ms"),
        "extra_pct":delta("wall_ms").zip(a["wall_ms"].as_f64()).map(|(d,m)|100.0*d/m)})
}

async fn measure() -> Result<()> {
    let out = PathBuf::from(
        std::env::var_os("HUD_TEST_JSON").context("Set HUD_TEST_JSON to a new file")?,
    );
    ensure!(!out.try_exists()?, "Choose a new output");
    let name = std::env::var("HUD_TEST_MODEL").unwrap_or_else(|_| "qwen3:0.6b".into());
    let mut cfg = Config {
        name: "Live collector control".into(),
        mode: "compare".into(),
        models: vec![name.clone()],
        speculative: true,
        workloads: vec!["json".into(), "free".into()],
        repeats: 12,
        max_tokens: 96,
        ..Config::default()
    };
    // Separate runs can put either task immediately after the idle gap.
    // Keep the chosen order fixed within each paired experiment.
    if std::env::var("HUD_TEST_REVERSE").as_deref() == Ok("1") {
        cfg.workloads.reverse();
    }
    cfg.validate()?;
    let folder = crate::cli::default_data_dir();
    std::fs::create_dir_all(&folder)?;
    let _lock = store::lease(&folder.join("lab-runner.lock"))?;
    let library = std::env::var_os("HUD_TEST_MODELS")
        .map(PathBuf::from)
        .map(|p| p.canonicalize())
        .transpose()?;
    let mut inventory = if let Some(p) = library.as_deref() {
        Some(Isolate::inventory(p).await?)
    } else {
        None
    };
    let source = inventory
        .as_ref()
        .map_or("http://127.0.0.1:11434", |host| host.url.as_str());
    let cat = Catalog::discover(source, Some(&cfg.models), None, library.as_deref()).await?;
    if let Some(host) = &mut inventory {
        host.stop().await;
    }
    cat.check(&cfg)?;
    let model = cat.model(&name)?;
    let fixtures = tasks::select(&cfg.workloads);
    let sensors = Sensors::new(cfg.memory_limit_mib);
    let work = async {
        sleep(Duration::from_millis(1600)).await;
        let started = now();
        let mut state = Session::start(&cat, &cfg, model, 2048, true, &sensors).await?;
        let mut measurements = Vec::new();
        let mut pairs = Vec::new();
        // Run the complete block once before any timed pairs so prompt prefix
        // state starts in the same position for every block.
        for task in &fixtures {
            let mut warm = rows(&cfg, model, task, 2048, 0, true, "warm");
            state.run(task, &mut warm).await?;
        }
        for round in 1..=cfg.repeats {
            let order = if round % 2 == 1 {
                [false, true]
            } else {
                [true, false]
            };
            let mut block = [Vec::new(), Vec::new()];
            for enabled in order {
                let monitor = enabled.then(|| Monitor::start(&state));
                sleep(Duration::from_secs(2)).await;
                let arm = usize::from(enabled);
                for task in &fixtures {
                    let mut r = rows(
                        &cfg,
                        model,
                        task,
                        2048,
                        round,
                        true,
                        if enabled { "collect" } else { "control" },
                    );
                    state.run(task, &mut r).await?;
                    r[0]["observer_enabled"] = json!(enabled);
                    r[0]["observer_order"] = json!(if order[0] { "BA" } else { "AB" });
                    block[arm].extend(r);
                }
                sleep(Duration::from_millis(600)).await;
                if let Some(monitor) = monitor {
                    let evidence = monitor.close().await?;
                    for row in &mut block[arm] {
                        row["observer"] = evidence.clone();
                    }
                }
            }
            pairs.extend(block[0].iter().zip(&block[1]).map(|(a, b)| paired(a, b)));
            measurements.extend(block.into_iter().flatten());
            eprintln!("completed observer control {round}/{}", cfg.repeats);
        }
        state.close().await;
        let mut summary = json!({});
        for task in &cfg.workloads {
            let select = |k: &str| {
                describe(
                    pairs
                        .iter()
                        .filter(|r| r["workload"] == *task && r["eligible"] == true)
                        .filter_map(|r| r[k].as_f64()),
                    false,
                )
            };
            summary[task] = json!({"extra_ms":select("extra_ms"),"extra_ttft_ms":select("extra_ttft_ms"),
                "extra_pct":select("extra_pct")});
        }
        eprintln!("Observed differences {summary}");
        let output = json!({"schema":"hud-observer-overhead-v1","created_at":started,"finished_at":now(),
            "hud_version":env!("CARGO_PKG_VERSION"),"hardware":cat.hardware,"model_info":cat.model_info,
            "ollama_version":cat.ollama_version,"backend_version":cat.backend_version,"config":cfg,
            "tasks":fixtures,"records":measurements,"pairs":pairs,"summary":summary});
        serde_json::to_writer(std::fs::File::create_new(out)?, &output)?;
        ensure!(
            pairs.iter().all(|p| p["eligible"] == true),
            "Review unmatched observer pairs"
        );
        Ok(())
    };
    tokio::select! {
        r=work=>r,
        _=async{
            loop {
                sleep(Duration::from_millis(160)).await;
                if sensors.stop_reason().is_some(){break;}
            }
        }=>anyhow::bail!("Safety stop: {:?}",sensors.stop_reason()),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "Requires an idle machine, local Ollama and HUD_TEST_JSON"]
async fn measure_live_collectors() -> Result<()> {
    tokio::select! {
        biased;
        _=crate::shutdown_signal()=>anyhow::bail!("Interrupted"),
        _=sleep(Duration::from_secs(900))=>anyhow::bail!("Probe timeout"),
        result=measure()=>result,
    }
}
