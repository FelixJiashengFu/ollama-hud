use super::*;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::time::Duration;

/// Opt-in integration probe. Never run GPU work on shared CI by default.
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "Requires a local Ollama, an installed model and an idle machine"]
async fn real_isolated_pair() -> Result<()> {
    let model = std::env::var("HUD_TEST_MODEL").unwrap_or("qwen3:0.6b".to_string());
    let backend = std::env::var("HUD_TEST_BACKEND").unwrap_or("ollama".to_string());
    let c = Config {
        models: vec![model.clone()],
        backend,
        workloads: vec!["copy".into(), "edit".into(), "free".into()],
        repeats: 1,
        trace: true,
        ..Config::default()
    };
    let cat =
        catalog::Catalog::discover("http://127.0.0.1:11434", Some(&c.models), None, None).await?;
    cat.check(&c)?;
    eprintln!("machine {:?} selected {:?}", cat.hardware, cat.model_info);
    let model = cat.model(&model)?;
    let sensors = sensors::Sensors::new(c.memory_limit_mib);
    tokio::time::sleep(Duration::from_millis(1600)).await;
    let mut records = Vec::<Value>::new();
    let tasks = tasks::select(&c.workloads);
    let run = async {
        for on in [false, true] {
            eprintln!("starting arm {on}");
            let mut s = runtime::Session::start(&cat, &c, model, 2048, on, &sensors).await?;
            for task in &tasks {
                let mut rows = runtime::rows(&c, model, task, 2048, 1, on, "probe");
                s.run(task, &mut rows).await?;
                let r = &rows[0];
                eprintln!(
                    "{} {} verified {} {} wall {} energy {} draft {} / {} [{}]",
                    r["id"],
                    r["status"],
                    r["verified"],
                    r["unverified_fields"],
                    r["wall_ms"],
                    r["energy_j"],
                    r["drafts"]["accepted"],
                    r["drafts"]["generated"],
                    r["drafts"]["status"]
                );
                if r["verified"] != true {
                    eprintln!(
                        "observed {} {} {}",
                        r["observed"], r["error"], r["sampling_observed"]
                    );
                }
                records.extend(rows);
            }
            s.close().await;
        }
        Ok::<_, anyhow::Error>(())
    };
    tokio::select! {
        result=run=>result?,
        reason=async{
            loop{
                tokio::time::sleep(Duration::from_millis(150)).await;
                if let Some(reason)=sensors.stop_reason(){break reason;}
            }
        }=>anyhow::bail!("safety: {reason}"),
        _=tokio::time::sleep(Duration::from_secs(480))=>anyhow::bail!("probe timeout")
    }
    let mut out = json!({"schema_version":1,"id":"smoke","name":"Synthetic A/B smoke","mode":"ab","models":c.models,"created_at":now(),"updated_at":now(),
        "status":"completed","hardware":cat.hardware,"model_info":cat.model_info,"ollama_version":cat.ollama_version,
        "backend_version":cat.backend_version,"hud_version":env!("CARGO_PKG_VERSION"),"config":c,"tasks":tasks,
        "records":records,"progress":{"done":records.len(),"total":records.len(),"stage":"complete"}});
    out["summary"] = analysis::summarize(&out);
    if let Ok(path) = std::env::var("HUD_TEST_JSON") {
        let f = std::fs::File::create_new(path)?;
        serde_json::to_writer_pretty(f, &out)?;
    }
    ensure!(
        out["summary"]["pairs"].as_array().unwrap().len() == tasks.len(),
        "An A/B pair was excluded: {}",
        out["summary"]["excluded_pairs"]
    );
    ensure!(
        records
            .iter()
            .any(|r| r["arm"] == "on" && r["drafts"]["generated"].as_u64().is_some_and(|v| v > 0)),
        "No confirmed drafts"
    );
    Ok(())
}
