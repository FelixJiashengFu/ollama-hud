//! Deterministic work units. Each measured arm starts with its own private
//! process and equal warmups. The scheduler never holds two resident models.
use super::{
    catalog::Catalog,
    config::{Config, MAX_ROWS},
    now,
    runtime::{self, Session},
    sensors::Sensors,
    store::Store,
    tasks, tuning,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{collections::HashSet, time::Instant};

pub struct Schedule<'a> {
    pub id: &'a str,
    pub store: &'a Store,
    pub catalog: &'a Catalog,
    pub sensors: &'a Sensors,
    pub started: Instant,
    pub elapsed: f64,
    pub records: Vec<Value>,
    pub pending: Vec<Value>,
    pub total: usize,
    pub seen: HashSet<String>,
    pub segment_id: String,
}
struct Arm<'a> {
    profile: &'a Config,
    model: &'a Value,
    ctx: u32,
    on: bool,
    round: usize,
    trial: Option<(&'static str, usize)>,
}
impl Arm<'_> {
    fn rows(&self, id: &str, task: &Value) -> Vec<Value> {
        let prefix = self.trial.map_or_else(
            || id.to_owned(),
            |(phase, index)| format!("{id}-{phase}-{index}"),
        );
        let mut rows = runtime::rows(
            self.profile,
            self.model,
            task,
            self.ctx,
            self.round,
            self.on,
            &prefix,
        );
        if let Some((phase, trial)) = self.trial {
            for r in &mut rows {
                r["phase"] = json!(phase);
                r["trial"] = json!(trial);
            }
        }
        rows
    }
}

impl Schedule<'_> {
    pub fn seconds(&self) -> f64 {
        self.elapsed + self.started.elapsed().as_secs_f64()
    }
    fn progress(&self, stage: &str, stress_s: Option<f64>) -> Result<()> {
        let n = self.records.len();
        let secs = self.seconds();
        self.store.patch(self.id, |v| {
            let eta = if let Some(wall) = stress_s {
                v["config"]["duration_s"]
                    .as_f64()
                    .map(|d| (d - wall).max(0.))
            } else {
                (self.total > 0 && n > 0)
                    .then(|| secs * self.total.saturating_sub(n) as f64 / n as f64)
            };
            let previous = v["progress"]["stress_s"].as_f64();
            let current = self.pending.first();
            v["progress"] = json!({
                "stage": stage, "total": self.total, "done": n,
                "elapsed_s": secs, "eta_s": eta, "stress_s": stress_s.or(previous),
                "current_model": current.map(|r| &r["model"]),
                "current_task": current.map(|r| &r["workload"]),
                "arm": current.map(|r| &r["arm"]),
                "batch_id": current.map(|r| &r["batch_id"])
            });
        })
    }
    fn commit(&mut self) -> Result<()> {
        ensure!(
            self.records.len() + self.pending.len() <= MAX_ROWS,
            "Study request limit reached"
        );
        for row in &mut self.pending {
            row["segment_id"] = json!(self.segment_id);
        }
        self.store.append(self.id, &self.pending)?;
        for row in self.pending.drain(..) {
            self.seen
                .insert(row["id"].as_str().unwrap_or_default().to_owned());
            self.records.push(row);
        }
        Ok(())
    }
    fn missing(&self, rows: &[Value]) -> bool {
        rows.iter()
            .all(|r| r["id"].as_str().is_some_and(|id| !self.seen.contains(id)))
    }
    fn fail_pending(&mut self, message: &str) -> Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        for row in &mut self.pending {
            row["status"] = json!("error");
            row["error"] = json!(message);
            row["verified"] = json!(false);
            row["failure_at"] = json!(now());
        }
        self.commit()
    }

    async fn arm(&mut self, arm: Arm<'_>, tasks: &[Value]) -> Result<()> {
        let missing = tasks
            .iter()
            .filter(|t| self.missing(&arm.rows(self.id, t)))
            .collect::<Vec<_>>();
        if missing.is_empty() {
            return Ok(());
        }
        self.pending = arm.rows(self.id, missing[0]);
        self.progress("loading", None)?;
        let result = Session::start(
            self.catalog,
            arm.profile,
            arm.model,
            arm.ctx,
            arm.on,
            self.sensors,
        )
        .await;
        let mut session = match result {
            Ok(s) => s,
            Err(e) => {
                // A rejected candidate can fail after attaching to its PID.
                // Disconnect it before the next allocation wait. A latched
                // pressure or limit violation is still a study-wide stop.
                self.sensors.set_runner(None);
                self.fail_pending(&e.to_string())?;
                if arm.trial.is_some_and(|(p, _)| p == "search")
                    && self.sensors.stop_reason().is_none()
                {
                    return Ok(());
                }
                return Err(e);
            }
        };
        for task in missing {
            self.pending = arm.rows(self.id, task);
            self.progress(arm.trial.map_or("measuring", |(phase, _)| phase), None)?;
            if let Err(e) = session.run(task, &mut self.pending).await {
                self.fail_pending(&e.to_string())?;
                session.close().await;
                return Err(e);
            }
            self.commit()?;
            self.progress("measuring", None)?;
        }
        session.close().await;
        Ok(())
    }

    pub async fn execute(&mut self, c: &Config) -> Result<()> {
        let work = tasks::select(&c.workloads);
        let first = self.catalog.model(&c.models[0])?;
        match c.mode.as_str() {
            "stress" => return self.stress(c, first, &work[0]).await,
            "tune" => return self.tune(c, first, &work).await,
            _ => {}
        }
        for m in &c.models {
            let model = self.catalog.model(m)?;
            for &ctx in &c.contexts {
                for round in 1..=c.repeats {
                    let order = if c.mode == "ab" {
                        vec![round % 2 == 0, round % 2 != 0]
                    } else {
                        vec![c.speculative]
                    };
                    let mut block = work.clone();
                    let n = block.len();
                    block.rotate_left((round - 1) % n);
                    for on in order {
                        self.arm(
                            Arm {
                                profile: c,
                                model,
                                ctx,
                                on,
                                round,
                                trial: None,
                            },
                            &block,
                        )
                        .await?;
                    }
                }
            }
        }
        Ok(())
    }

    async fn tune(&mut self, c: &Config, model: &Value, tasks: &[Value]) -> Result<()> {
        let profiles = tuning::candidates(c, model, &self.catalog.features);
        self.total = profiles.iter().map(|p| 2 * p.parallel).sum::<usize>()
            + c.repeats.max(3) * 2 * c.parallel;
        self.store
            .patch(self.id, |v| v["tuning_configs"] = json!(profiles))?;
        for (trial, p) in profiles.iter().enumerate() {
            self.catalog.check(p)?;
            for round in 1..=2 {
                self.arm(
                    Arm {
                        profile: p,
                        model,
                        ctx: p.contexts[0],
                        on: p.speculative,
                        round,
                        trial: Some(("search", trial)),
                    },
                    tasks,
                )
                .await?;
                if self
                    .records
                    .last()
                    .is_some_and(|v| v["trial"] == trial && v["status"] == "error")
                {
                    break;
                }
            }
        }
        if let Some(best) =
            tuning::finalist(c, &self.records).filter(|&b| b > 0 && b < profiles.len())
        {
            self.total = self
                .records
                .iter()
                .filter(|r| r["phase"] == "search")
                .count()
                + c.repeats.max(3) * (profiles[0].parallel + profiles[best].parallel);
            for round in 1..=c.repeats.max(3) {
                for trial in if round % 2 == 1 { [0, best] } else { [best, 0] } {
                    let p = &profiles[trial];
                    self.arm(
                        Arm {
                            profile: p,
                            model,
                            ctx: p.contexts[0],
                            on: p.speculative,
                            round,
                            trial: Some(("validation", trial)),
                        },
                        tasks,
                    )
                    .await?;
                }
            }
        }
        Ok(())
    }

    async fn stress(&mut self, c: &Config, model: &Value, task: &Value) -> Result<()> {
        let ctx = c.contexts[0];
        let accumulated = self
            .records
            .last()
            .and_then(|r| r["stress_s"].as_f64())
            .unwrap_or(0.);
        self.pending = runtime::rows(c, model, task, ctx, 1, c.speculative, self.id);
        self.progress("loading", Some(accumulated))?;
        let mut session =
            Session::start(self.catalog, c, model, ctx, c.speculative, self.sensors).await?;
        let start = Instant::now();
        let mut failures = 0;
        let mut round = self
            .records
            .last()
            .and_then(|r| r["round"].as_u64())
            .unwrap_or(0) as usize;
        while accumulated + start.elapsed().as_secs_f64() < c.duration_s as f64 {
            ensure!(
                self.records.len() + c.parallel <= MAX_ROWS,
                "Sustained run reached the 4096-request limit"
            );
            round += 1;
            self.pending = runtime::rows(c, model, task, ctx, round, c.speculative, self.id);
            self.progress(
                "sustained",
                Some(accumulated + start.elapsed().as_secs_f64()),
            )?;
            let result = session.run(task, &mut self.pending).await;
            let seconds = accumulated + start.elapsed().as_secs_f64();
            for r in &mut self.pending {
                r["stress_s"] = json!(seconds);
            }
            if let Err(e) = result {
                self.fail_pending(&e.to_string())?;
                session.close().await;
                return Err(e).context("Sustained run interrupted");
            }
            if self.pending.iter().any(|r| r["status"] != "ok") {
                failures += 1;
            } else {
                failures = 0;
            }
            self.commit()?;
            self.progress("sustained", Some(seconds))?;
            ensure!(failures < 3, "Three consecutive failed batches");
        }
        session.close().await;
        Ok(())
    }
}
