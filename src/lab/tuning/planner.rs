//! Bounded coarse grid. Each alternative changes one control from the supplied
//! profile or a required parent setting (Flash for quantized KV, speculation
//! for N-gram controls). Omit unobservable TTL changes from a warm benchmark.
use crate::lab::Config;
use crate::lab::config::CONTEXTS;
use serde_json::Value;

pub fn candidates(c: &Config, model: &Value, features: &[String]) -> Vec<Config> {
    let mut profiles = vec![c.clone()];
    let Some(&ctx) = c.contexts.first() else {
        return profiles;
    };
    let supported = |field: &str| features.iter().any(|name| name == field);
    let small = model["size_bytes"]
        .as_u64()
        .is_some_and(|v| v <= 3584 * 1024 * 1024);
    let tiny = model["size_bytes"]
        .as_u64()
        .is_some_and(|v| v <= 1024 * 1024 * 1024);
    let limit = model["context_length"].as_u64().unwrap_or(ctx as u64);
    let mut push = |axis: &str, alternative: Config| {
        if profiles.len() < c.max_trials
            && supported(axis)
            && alternative.validate().is_ok()
            && !profiles.contains(&alternative)
        {
            profiles.push(alternative);
        }
    };
    let alt_ctx = |n| Config {
        contexts: vec![n],
        ..c.clone()
    };
    let compact = CONTEXTS
        .iter()
        .rev()
        .copied()
        .find(|&n| n < ctx && n >= c.max_tokens.saturating_add(384));
    let width = if c.parallel > 1 { 1 } else { 2 };
    let parallel = Config {
        parallel: width,
        ..c.clone()
    };
    let cache = Config {
        cache: if c.cache == "warm" { "cold" } else { "warm" }.into(),
        ..c.clone()
    };
    let other_batch = Config {
        batch: if c.batch > 128 {
            c.batch / 2
        } else {
            c.batch * 2
        },
        ..c.clone()
    };
    let requested = Config {
        speculative: !c.speculative,
        ..c.clone()
    };
    let widen = c.objective != "energy" && (width == 1 || (small && ctx <= 4096));
    let interactive = matches!(c.objective.as_str(), "latency" | "ttft");
    if c.objective == "throughput" && widen {
        push("parallel", parallel.clone());
    }
    if c.objective == "memory"
        && let Some(n) = compact
    {
        push("ctx", alt_ctx(n));
    }
    push("speculative", requested);
    if interactive {
        push("cache", cache.clone());
    }
    push("batch", other_batch);
    if let Some(n) = compact {
        push("ctx", alt_ctx(n));
    }
    if widen {
        push("parallel", parallel);
    }
    push("cache", cache);

    if c.kv == "f16" {
        let flash = if c.flash == "on" { "off" } else { "on" };
        push(
            "flash",
            Config {
                flash: flash.into(),
                ..c.clone()
            },
        );
    }
    if supported("flash") && c.flash != "off" {
        for kv in ["q8_0", "f16", "q4_0"] {
            if kv != c.kv {
                push(
                    "kv",
                    Config {
                        flash: "on".into(),
                        kv: kv.into(),
                        ..c.clone()
                    },
                );
                break;
            }
        }
    }
    push(
        "threads",
        Config {
            threads: if c.threads == 0 { 4 } else { 0 },
            ..c.clone()
        },
    );
    if c.backend == "llama-server" && supported("speculative") {
        let enabled = Config {
            speculative: true,
            ..c.clone()
        };
        push(
            "ngram_m",
            Config {
                ngram_m: if c.ngram_m >= 24 { 16 } else { 32 },
                ..enabled.clone()
            },
        );
        push(
            "ngram_n",
            Config {
                ngram_n: if c.ngram_n >= 8 { 6 } else { 12 },
                ..enabled.clone()
            },
        );
        push(
            "ngram_hits",
            Config {
                ngram_hits: if c.ngram_hits == 1 { 2 } else { 1 },
                ..enabled
            },
        );
    }
    if c.gpu_layers >= 0 {
        push(
            "gpu_layers",
            Config {
                gpu_layers: -1,
                ..c.clone()
            },
        );
    } else if small && let Some(layers @ 8..=256) = model["block_count"].as_i64() {
        push(
            "gpu_layers",
            Config {
                gpu_layers: layers as i32 - 2,
                ..c.clone()
            },
        );
    }

    // Explore the other direction only after covering the available axes.
    if c.batch <= 1024 {
        push(
            "batch",
            Config {
                batch: c.batch * 2,
                ..c.clone()
            },
        );
    }
    push(
        "batch",
        Config {
            batch: 128,
            ..c.clone()
        },
    );
    if small
        && let Some(n) = CONTEXTS
            .into_iter()
            .find(|&n| n > ctx && n <= 8192 && u64::from(n) <= limit)
    {
        push("ctx", alt_ctx(n));
    }
    if tiny && ctx <= 2048 && c.objective != "energy" {
        push(
            "parallel",
            Config {
                parallel: 4,
                ..c.clone()
            },
        );
    }
    if supported("flash") && c.flash != "off" {
        push(
            "kv",
            Config {
                flash: "on".into(),
                kv: "q4_0".into(),
                ..c.clone()
            },
        );
    }
    if c.flash == "auto" && c.kv == "f16" {
        push(
            "flash",
            Config {
                flash: "off".into(),
                ..c.clone()
            },
        );
    }
    push(
        "threads",
        Config {
            threads: 8,
            ..c.clone()
        },
    );
    profiles
}
