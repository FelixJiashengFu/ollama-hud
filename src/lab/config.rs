use super::tasks;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;

pub const MAX_ROWS: usize = 4096;
pub const CONTEXTS: [u32; 7] = [512, 1024, 2048, 4096, 8192, 16384, 32768];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub name: String,
    pub description: String,
    pub notes: String,
    pub mode: String,
    pub models: Vec<String>,
    pub workloads: Vec<String>,
    pub contexts: Vec<u32>,
    pub repeats: usize,
    pub warmups: usize,
    pub seed: u32,
    pub temperature: f64,
    pub max_tokens: u32,
    pub parallel: usize,
    pub speculative: bool,
    pub batch: u32,
    pub threads: u32,
    pub gpu_layers: i32,
    pub kv: String,
    pub flash: String,
    pub ngram_n: u32,
    pub ngram_m: u32,
    pub ngram_hits: u32,
    pub cache: String,
    pub keep_alive_s: u32,
    pub duration_s: u64,
    pub budget_s: u64,
    pub max_trials: usize,
    pub memory_limit_mib: u64,
    pub objective: String,
    pub save_outputs: bool,
    pub trace: bool,
    pub backend: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            name: "N-gram A/B".into(),
            description: String::new(),
            notes: String::new(),
            mode: "ab".into(),
            models: vec![],
            workloads: vec!["copy".into()],
            contexts: vec![2048],
            repeats: 6,
            warmups: 2,
            seed: 42,
            temperature: 0.,
            max_tokens: 128,
            parallel: 1,
            speculative: false,
            batch: 512,
            threads: 0,
            gpu_layers: -1,
            kv: "f16".into(),
            flash: "auto".into(),
            ngram_n: 12,
            ngram_m: 48,
            ngram_hits: 1,
            cache: "cold".into(),
            keep_alive_s: 300,
            duration_s: 60,
            budget_s: 3600,
            max_trials: 8,
            memory_limit_mib: 0,
            objective: "balanced".into(),
            save_outputs: false,
            trace: false,
            backend: "ollama".into(),
        }
    }
}

fn distinct<T: Eq + std::hash::Hash>(v: &[T]) -> bool {
    !v.is_empty() && v.iter().collect::<HashSet<_>>().len() == v.len()
}
pub(super) fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 192
        && name.is_ascii()
        && !name.starts_with('-')
        && name.split(['/', ':']).all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
        })
        && name.matches(':').count() <= 1
        && !name.ends_with(":cloud")
        && !name.ends_with("-cloud")
}
impl Config {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.name.trim().is_empty()
                && self.name.len() <= 320
                && self.notes.len() <= 8192
                && self.description.len() <= 4096,
            "Invalid or oversized study name, notes or description"
        );
        ensure!(
            matches!(
                self.mode.as_str(),
                "ab" | "compare" | "context" | "stress" | "tune"
            ),
            "Unknown study mode"
        );
        ensure!(
            matches!(self.backend.as_str(), "ollama" | "llama-server"),
            "Unknown engine"
        );
        ensure!(
            distinct(&self.models)
                && self.models.len() <= 8
                && self.models.iter().all(|m| safe_name(m)),
            "Select 1–8 distinct local model tags"
        );
        ensure!(
            distinct(&self.workloads)
                && self.workloads.len() <= tasks::TASK_COUNT
                && tasks::select(&self.workloads).len() == self.workloads.len(),
            "Select known, unique workloads"
        );
        ensure!(
            distinct(&self.contexts) && self.contexts.iter().all(|n| CONTEXTS.contains(n)),
            "Invalid context selection"
        );
        if matches!(self.mode.as_str(), "tune" | "stress") {
            ensure!(
                self.models.len() == 1 && self.workloads.len() == 1 && self.contexts.len() == 1,
                "Select one model, workload and context for this mode"
            );
        }
        ensure!(
            (1..=30).contains(&self.repeats)
                && (1..=5).contains(&self.warmups)
                && (1..=4).contains(&self.parallel),
            "Repetition, warmup or parallel count outside bounds"
        );
        ensure!(
            (0.0..=2.0).contains(&self.temperature)
                && self.seed <= i32::MAX as u32
                && (16..=1024).contains(&self.max_tokens)
                && self.contexts.iter().all(|ctx| *ctx > self.max_tokens),
            "Invalid temperature, seed or output budget"
        );
        ensure!(
            (32..=2048).contains(&self.batch)
                && self.threads <= 128
                && (-1..=256).contains(&self.gpu_layers),
            "Invalid batch size, CPU threads or GPU layers"
        );
        ensure!(
            matches!(self.kv.as_str(), "f16" | "q8_0" | "q4_0")
                && matches!(self.flash.as_str(), "auto" | "on" | "off")
                && matches!(self.cache.as_str(), "cold" | "warm"),
            "Unknown cache or attention mode"
        );
        ensure!(
            self.kv == "f16" || self.flash == "on",
            "Quantized KV requires Flash Attention on"
        );
        ensure!(
            (2..=64).contains(&self.ngram_n)
                && (2..=128).contains(&self.ngram_m)
                && (1..=8).contains(&self.ngram_hits),
            "Bad N-gram settings"
        );
        ensure!(
            self.backend == "llama-server"
                || (self.ngram_n, self.ngram_m, self.ngram_hits) == (12, 48, 1),
            "Custom N-gram parameters require the bundled llama-server engine"
        );
        ensure!(
            (30..=3600).contains(&self.keep_alive_s)
                && (10..=7200).contains(&self.duration_s)
                && (30..=86400).contains(&self.budget_s)
                && (2..=24).contains(&self.max_trials)
                && self.memory_limit_mib <= 131072,
            "Invalid time, trial or memory limit"
        );
        ensure!(
            matches!(
                self.objective.as_str(),
                "throughput" | "latency" | "ttft" | "memory" | "energy" | "balanced"
            ),
            "Invalid objective"
        );
        ensure!(
            self.mode != "tune" || self.objective != "energy" || self.parallel == 1,
            "Energy tuning needs isolated single requests"
        );
        ensure!(
            self.request_count() <= MAX_ROWS,
            "Study exceeds 4096 requests, split it into smaller studies"
        );
        Ok(())
    }
    pub fn request_count(&self) -> usize {
        match self.mode.as_str() {
            "stress" => 0,
            "tune" => (self.max_trials + self.repeats.max(3)) * 2,
            _ => {
                self.models.len()
                    * self.workloads.len()
                    * self.contexts.len()
                    * self.repeats
                    * self.parallel
                    * if self.mode == "ab" { 2 } else { 1 }
            }
        }
    }
    pub fn params(&self, ctx: u32, on: bool) -> Value {
        json!({"ctx":ctx,"parallel":self.parallel,"batch":self.batch,"threads":self.threads,
            "gpu_layers":self.gpu_layers,"kv":self.kv,"flash":self.flash,"ngram_n":self.ngram_n,
            "ngram_m":self.ngram_m,"ngram_hits":self.ngram_hits,"cache":self.cache,
            "keep_alive_s":if self.backend=="ollama"{Some(self.keep_alive_s)}else{None},
            "speculative":on,"backend":self.backend,"warmups":self.warmups,"trace":self.trace})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_before_scheduling() {
        let mut c: Config = serde_json::from_value(json!({"models":["qwen3:8b"]})).unwrap();
        c.validate().unwrap();
        assert_eq!(c.request_count(), 12);
        for tag in [
            "",
            "../foo",
            "x:cloud",
            "x-cloud",
            "x\\y",
            "evil;echo",
            "https://x",
            "x :y",
            "--help",
        ] {
            assert!(!safe_name(tag));
        }
        assert!(serde_json::from_value::<Config>(json!({"exe":"bash"})).is_err());
        c.contexts = vec![2048, 2048];
        assert!(c.validate().is_err());
        c.contexts = vec![512];
        c.max_tokens = 512;
        assert!(c.validate().is_err());
        c.max_tokens = 64;
        c.repeats = 0;
        assert!(c.validate().is_err());
    }
}
