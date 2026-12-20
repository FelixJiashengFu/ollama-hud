//! Counter semantics, missing evidence, log boundaries and replay compatibility.
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::time::Instant;

use ollama_hud::drafts::{
    DraftStats, DraftWindow, parse_exclusive, parse_metrics_delta, parse_response,
    parse_slot_interval, parse_statistics_delta,
};
use ollama_hud::log_parser::LogParser;
use ollama_hud::models::{FlightRecord, RunnerView, Snapshot, SortieRecord, TaskInfo};
use ollama_hud::recorder::{FlightRecorder, LoadedRecording};
use ollama_hud::request::Capture;
use ollama_hud::state::{AppState, EngineState};
use ollama_hud::storage::FlightStore;
use serde_json::{Value, json};

#[test]
fn replays_sanitized_ollama_and_native_llama_server_probe_evidence() {
    let data: Value =
        serde_json::from_str(include_str!("fixtures/ollama-0.40.21-drafts.json")).unwrap();
    let lines = |values: &Value| {
        let lines: Vec<_> = values
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap())
            .collect();
        lines.join("\n") + "\n"
    };
    let evidence = |kind: &str, index: usize| {
        let current = &data[kind][index];
        let previous = &data[kind][index - 1];
        let log = lines(&current["log"]);
        let mut d = parse_response(&current["final"])
            .reconcile(parse_exclusive(&log))
            .reconcile(parse_metrics_delta(
                &lines(&previous["metrics"]),
                &lines(&current["metrics"]),
            ))
            .reconcile(parse_statistics_delta(&lines(&previous["log"]), &log));
        if let Some(received) = current["received_tokens"].as_u64() {
            d.confirm_output(&current["final"], received, 2048);
        }
        assert_eq!(d.status, "measured");
        d
    };
    let direct = evidence("native", 1);
    assert_eq!(
        direct.source,
        "response+task_log+metrics_delta+statistics_delta"
    );
    assert_eq!((direct.accepted, direct.generated), (Some(22), Some(32)));
    assert_eq!(direct.contribution, Some(22.0 / 30.0));
    assert!(direct.is_consistent(Some(30)));
    assert_eq!(direct.verification_steps, Some(2));
    assert_eq!(direct.mean_accepted_length, Some(11.));
    let trace = direct.steps.unwrap();
    assert_eq!(
        trace
            .iter()
            .map(|s| (s.accepted, s.generated))
            .collect::<Vec<_>>(),
        vec![(16, 16), (6, 16)]
    );
    let copy = evidence("ollama", 1);
    assert!(copy.is_consistent(Some(128)));
    assert_eq!((copy.accepted, copy.generated), (Some(44), Some(320)));
    assert_eq!(copy.contribution, None);
    assert_eq!(copy.verification_steps, Some(11));
    assert_eq!(copy.attempts, Some(82));
    assert_eq!(copy.mean_accepted_length, Some(4.));
    assert_eq!(
        copy.accepted_length_histogram,
        Some(vec![0, 5, 0, 0, 0, 0, 3, 3])
    );
    assert!(copy.steps.is_none());
    let free = evidence("ollama", 2);
    assert!(free.is_consistent(Some(50)));
    assert_eq!(free.task_id, Some(94));
    assert_eq!(free.generated, Some(0));
    assert!(free.acceptance.is_none());
    let mut parser = LogParser::default();
    parser.ingest_chunk(START);
    parser.ingest_chunk("srv load_model: initializing, n_slots = 1, n_ctx_slot = 2048\n");
    for event in data["ollama"].as_array().unwrap() {
        let chunk = lines(&event["log"]);
        for bytes in chunk.as_bytes().chunks(13) {
            parser.ingest_chunk(std::str::from_utf8(bytes).unwrap());
        }
    }
    let observed = parser.recent_tasks(6000, 3);
    assert_eq!(observed[1].ctx, Some(2048));
    assert_eq!(observed[1].prompt_tokens, Some(268));
    assert_eq!(observed[1].cached, Some(3));
    assert_eq!(observed[0].drafts.as_ref().unwrap().generated, Some(0));
    assert_eq!(observed[1].drafts.as_ref().unwrap().accepted, Some(44));
    assert_eq!(observed[2].drafts.as_ref().unwrap().generated, None);
}

const START: &str = "msg=\"starting llama-server\" args=\"--port 6000\"\n";
const PROMPT: &str = "slot   operator(): id  0 | task 7 | new prompt, n_ctx_slot = 2048, n_keep = 4, task.n_tokens = 268\n";
const EVAL: &str = "slot print_timing: id  0 | task 7 |        eval time = 8597.68 ms / 128 tokens\nslot print_timing: id  0 | task 7 |       total time = 9651.22 ms / 393 tokens\n";
const REPORT: &str = "slot print_timing: id  0 | task 7 | draft acceptance = 0.13750 ( 44 accepted / 320 generated), mean len = 5.00\n";
const RELEASE: &str =
    "slot      release: id  0 | task 7 | stop processing: n_tokens = 395, truncated = 0\n";
const STATS_0: &str = "spec common_specu: statistics     ngram-simple: #calls(b,g,a) = 1 2 0, #gen drafts = 0, #acc drafts = 0, #gen tokens = 0, #acc tokens = 0, dur(b,g,a) = 0.001, 1.555, 0.000 ms\n";
const STATS_1: &str = "spec common_specu: statistics     ngram-simple: #calls(b,g,a) = 2 84 11, #gen drafts = 11, #acc drafts = 11, #gen tokens = 320, #acc tokens = 44, #mean acc len = 5.00, #acc rate/pos = (1.000, 0.545), dur(b,g,a) = 0.001, 1.613, 35.897 ms\n";
const STATS_2: &str = "spec common_specu: statistics     ngram-simple: #calls(b,g,a) = 3 132 11, #gen drafts = 11, #acc drafts = 11, #gen tokens = 320, #acc tokens = 44, #mean acc len = 5.00, #acc rate/pos = (1.000, 0.545), dur(b,g,a) = 0.001, 1.620, 35.897 ms\n";

fn metrics(output: u64, proposed: u64, accepted: u64, steps: u64, positions: &[u64]) -> String {
    let mut m = format!(
        "llamacpp:tokens_predicted_total {output}\n\
        llamacpp:spec_decode_num_draft_tokens_total {proposed}\n\
        llamacpp:spec_decode_num_accepted_tokens_total {accepted}\n\
        llamacpp:spec_decode_num_drafts_total {steps}\n\
        llamacpp:requests_processing 0\n"
    );
    for (i, v) in positions.iter().enumerate() {
        writeln!(
            m,
            "llamacpp:spec_decode_num_accepted_tokens_per_pos_total{{position=\"{i}\"}} {v}"
        )
        .unwrap();
    }
    m
}

#[test]
fn direct_counters_keep_missing_zero_all_rejected_and_all_accepted_distinct() {
    let missing = parse_response(&json!({"predicted_n":50}));
    assert_eq!(missing.status, "unavailable");
    assert!(missing.generated.is_none());
    let zero = parse_response(&json!({"draft_n":0,"draft_n_accepted":0}));
    assert_eq!(zero.generated, Some(0));
    assert_eq!(zero.acceptance, None);
    assert_eq!(zero.rejection, None);
    let none = parse_response(&json!({"timings":{"draft_n":10,"draft_n_accepted":0}}));
    assert_eq!((none.acceptance, none.rejection), (Some(0.0), Some(1.0)));
    let all = parse_response(&json!({"draft_n":10,"draft_n_accepted":10}));
    assert_eq!((all.acceptance, all.rejected), (Some(1.0), Some(0)));
    assert_eq!(all.contribution, None);
    for invalid in [
        json!({"draft_n":4,"draft_n_accepted":5}),
        json!({"draft_n":4}),
        json!({"draft_n":1.5,"draft_n_accepted":1}),
        json!({"draft_n":4,"draft_n_accepted":-1}),
    ] {
        let d = parse_response(&invalid);
        assert_eq!(d.status, "invalid");
        assert_eq!(d.accepted, None);
    }
}

#[test]
fn output_contribution_requires_a_complete_native_token_stream_and_cache_identity() {
    let end = json!({
        "stop":true, "stop_type":"eos", "stopping_word":"", "truncated":false,
        "tokens_evaluated":53, "tokens_predicted":30, "tokens_cached":82,
        "timings":{"predicted_n":30, "draft_n":32, "draft_n_accepted":22}
    });
    let mut stats = parse_response(&end);
    assert_eq!(stats.contribution, None);
    stats.confirm_output(&end, 30, 2048);
    assert_eq!(stats.contribution, Some(22.0 / 30.0));
    for (key, bad) in [
        ("stop", json!(false)),
        ("tokens_cached", json!(83)),
        ("tokens_predicted", json!(12)),
        ("truncated", json!(true)),
        ("stop_type", json!("word")),
        ("stopping_word", json!("end")),
    ] {
        let mut changed = end.clone();
        changed[key] = bad;
        stats.confirm_output(&changed, 30, 2048);
        assert_eq!(stats.contribution, None, "{key}");
    }
    stats.confirm_output(&end, 29, 2048);
    assert_eq!(stats.contribution, None);
    stats.confirm_output(&end, 30, 80);
    assert_eq!(stats.contribution, None);
}

#[test]
fn capture_invalidates_every_overlapping_generation_even_if_one_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("server.log");
    fs::write(&log, format!("{START}{STATS_0}")).unwrap();
    let capture = || Capture::start("http://127.0.0.1:11434", Some(&log), None);
    let outer = capture();
    let inner = capture();
    let abort = capture();
    drop(abort);
    let end = json!({"done":true,"eval_count":128});
    let append = || {
        fs::OpenOptions::new()
            .append(true)
            .open(&log)
            .unwrap()
            .write_all(format!("{PROMPT}{EVAL}{REPORT}{RELEASE}").as_bytes())
            .unwrap()
    };
    append();
    let first = inner.finish(&end);
    let second = outer.finish(&end);
    assert_ne!(first["request_id"], second["request_id"]);
    for record in [&first, &second] {
        assert_eq!(record["drafts"]["status"], "ambiguous");
        assert_eq!(record["drafts"]["generated"], Value::Null);
    }
    let normal = capture();
    append();
    let result = normal.finish(&end);
    assert_eq!(result["drafts"]["accepted"], 44);
    assert_eq!(result["runner_port"], 6000);
    let active = capture();
    drop(capture());
    let direct = active.finish(&json!({"done":true,"timings":{"draft_n":4,"draft_n_accepted":1}}));
    assert_eq!(direct["drafts"]["accepted"], 1);
    assert_eq!(direct["drafts"]["source"], "response");
}

#[test]
fn capture_uses_only_matching_loopback_context_and_never_reads_a_remote_log() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("server.log");
    fs::write(&log, START).unwrap();
    let end = json!({"done":true,"eval_count":128});
    let make_state = |base: &str| {
        AppState::new(
            base.into(),
            log.clone(),
            false,
            String::new(),
            String::new(),
            false,
            FlightStore::in_memory(),
        )
    };
    let base = "http://127.0.0.1:22222";
    let state = make_state(base);
    let wrong = Capture::start("http://localhost:22223", None, Some(state.clone()));
    let remote = Capture::start("https://llm.example.com", Some(&log), None);
    let local = Capture::start(base, None, Some(state.clone()));
    fs::OpenOptions::new()
        .append(true)
        .open(&log)
        .unwrap()
        .write_all(format!("{PROMPT}{EVAL}{REPORT}{RELEASE}").as_bytes())
        .unwrap();
    assert_eq!(wrong.finish(&end)["drafts"]["status"], "unavailable");
    assert_eq!(remote.finish(&end)["drafts"]["status"], "unavailable");
    assert_eq!(local.finish(&end)["drafts"]["accepted"], 44);
    state.inner.write().unwrap().models =
        vec![json!({"name":"model-a"}), json!({"name":"model-b"})];
    let conflict = Capture::start(base, None, Some(state));
    assert_eq!(conflict.finish(&end)["drafts"]["status"], "ambiguous");
}

#[test]
fn app_reader_revalidates_rotated_paths_and_overlap_even_with_matching_prefixes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    let rotated = dir.path().join("old.log");
    let base = "http://127.0.0.1:23001";
    let state = AppState::new(
        base.into(),
        path.clone(),
        false,
        String::new(),
        String::new(),
        false,
        FlightStore::in_memory(),
    );
    let end = json!({"done":true,"eval_count":128});
    let contents = format!("{START}{STATS_0}");
    let generation = format!("{PROMPT}{EVAL}{REPORT}{STATS_1}{RELEASE}");
    let append = |p: &std::path::Path| {
        fs::OpenOptions::new()
            .append(true)
            .open(p)
            .unwrap()
            .write_all(generation.as_bytes())
            .unwrap();
    };
    let capture = || Capture::start(base, None, Some(state.clone()));
    fs::write(&path, &contents).unwrap();
    let first = capture();
    fs::rename(&path, &rotated).unwrap();
    fs::write(&path, &contents).unwrap();
    // The old and new files have identical contents, anchors, and sizes.
    // Reusing a cached handle without checking identity would accept this.
    append(&rotated);
    append(&path);
    let rejected = first.finish(&end);
    assert_eq!(rejected["drafts"]["status"], "ambiguous");
    assert!(rejected["drafts"]["generated"].is_null());
    fs::write(&path, &contents).unwrap();
    let current = capture();
    append(&path);
    assert_eq!(current.finish(&end)["drafts"]["accepted"], 44);
    let a = capture();
    let b = capture();
    drop(b);
    append(&path);
    assert_eq!(a.finish(&end)["drafts"]["status"], "ambiguous");
    let partial = capture();
    fs::write(&path, "x".repeat(4096)).unwrap();
    append(&path);
    assert_eq!(partial.finish(&end)["drafts"]["status"], "ambiguous");
}

/// CPU and local temporary-file I/O only. The appender stays open like a
/// private Ollama child. Append a real observed log before each capture,
/// then time the cursor around exactly one further request. Writes, output
/// checks and fixture setup are excluded. No model, sockets or clients run.
/// cargo test --release --test drafts measure_capture_io -- --ignored --nocapture --test-threads=1
#[test]
#[ignore = "opt-in local filesystem microbenchmark"]
fn measure_capture_io() {
    use std::time::Duration;
    const SAMPLES: usize = 40;
    const WARMUPS: usize = 4;
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/ollama-0.40.21-drafts.json")).unwrap();
    let log = |i: usize| {
        let lines: Vec<_> = fixture["ollama"][i]["log"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap())
            .collect();
        (lines.join("\n") + "\n").into_bytes()
    };
    let prior = log(0);
    let request = log(1);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    let mut writer = fs::OpenOptions::new()
        .append(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    while writer.metadata().unwrap().len() < 65536 {
        writer.write_all(&prior).unwrap();
    }
    let base = "http://127.0.0.1:23002";
    let state = AppState::new(
        base.into(),
        path.clone(),
        false,
        String::new(),
        String::new(),
        false,
        FlightStore::in_memory(),
    );
    let end = json!({"done":true,"eval_count":128});
    let mut records: [Vec<(Duration, Duration)>; 3] =
        std::array::from_fn(|_| Vec::with_capacity(SAMPLES));
    for round in 0..SAMPLES + WARMUPS {
        // Rotate the order to avoid permanently favoring a warm reader.
        for lane in 0..records.len() {
            let index = (lane + round) % records.len();
            writer.write_all(&prior).unwrap();
            let (opening, closing) = if index == 0 {
                let start = Instant::now();
                let cursor = DraftWindow::open(&path).unwrap();
                let opening = start.elapsed();
                writer.write_all(&request).unwrap();
                let finish = Instant::now();
                let d = cursor.finish(&path, Some(128));
                let closing = finish.elapsed();
                assert_eq!((d.accepted, d.generated), (Some(44), Some(320)));
                (opening, closing)
            } else {
                let app = (index == 2).then(|| state.clone());
                let start = Instant::now();
                let capture =
                    Capture::start(base, if app.is_none() { Some(&path) } else { None }, app);
                let opening = start.elapsed();
                writer.write_all(&request).unwrap();
                let finish = Instant::now();
                let data = capture.finish(&end);
                let closing = finish.elapsed();
                assert_eq!(data["drafts"]["accepted"], 44);
                assert_eq!(data["drafts"]["generated"], 320);
                assert_eq!(data["drafts"]["attempts"], 82);
                (opening, closing)
            };
            if round >= WARMUPS {
                records[index].push((opening, closing));
            }
        }
    }
    let stats = |durations: Vec<Duration>| {
        let mut us: Vec<_> = durations.iter().map(|v| v.as_secs_f64() * 1e6).collect();
        us.sort_by(f64::total_cmp);
        let quantile = |p: f64| {
            let i = p * (us.len() - 1) as f64;
            let (lo, hi) = (us[i.floor() as usize], us[i.ceil() as usize]);
            lo + i.fract() * (hi - lo)
        };
        json!({"p50_us":quantile(0.5),"p95_us":quantile(0.95)})
    };
    for (mode, rows) in ["fresh_cursor", "uncached_capture", "app_capture"]
        .into_iter()
        .zip(records)
    {
        let result = json!({
            "mode":mode,"n":rows.len(),"warmups":WARMUPS,"request_bytes":request.len(),
            "start":stats(rows.iter().map(|r|r.0).collect()),
            "finish":stats(rows.iter().map(|r|r.1).collect()),
            "combined":stats(rows.iter().map(|r|r.0+r.1).collect())
        });
        println!("{result}");
    }
}

#[test]
fn paired_metrics_give_exact_verification_steps_and_accepted_length_histogram() {
    let before = metrics(4, 0, 0, 0, &[]);
    let after = metrics(132, 320, 44, 11, &[11, 6, 6, 6, 6, 6, 3, 0]);
    let d = parse_metrics_delta(&before, &after);
    assert_eq!(d.status, "measured");
    assert_eq!(
        (d.generated, d.accepted, d.rejected),
        (Some(320), Some(44), Some(276))
    );
    assert_eq!(d.verification_steps, Some(11));
    assert_eq!(d.mean_accepted_length, Some(4.0));
    assert_eq!(
        d.accepted_length_histogram,
        Some(vec![0, 5, 0, 0, 0, 0, 3, 3])
    );
    assert!(d.steps.is_none());
    let next = metrics(182, 320, 44, 11, &[11, 6, 6, 6, 6, 6, 3, 0]);
    let zero = parse_metrics_delta(&after, &next);
    assert_eq!(zero.generated, Some(0));
    assert_eq!(zero.acceptance, None);
    assert_eq!(zero.mean_accepted_length, None);
    let all_rejected = parse_metrics_delta(&before, &metrics(10, 3, 0, 2, &[0, 0]));
    assert_eq!(all_rejected.accepted_length_histogram, Some(vec![2]));
}

#[test]
fn reject_counter_resets_missing_series_noninteger_overlap_and_stale_snapshots() {
    let first = metrics(4, 3, 2, 1, &[1, 1]);
    let second = metrics(8, 8, 4, 2, &[2, 2]);
    assert_eq!(parse_metrics_delta(&second, &first).status, "ambiguous");
    assert_eq!(parse_metrics_delta(&first, &first).status, "unavailable");
    assert_eq!(parse_metrics_delta("", &second).status, "unavailable");
    assert_eq!(
        parse_metrics_delta(&first, &second.replace("processing 0", "processing 1")).status,
        "ambiguous"
    );
    assert_eq!(
        parse_metrics_delta(&first, &second.replace("processing 0", "processing 1.2")).status,
        "invalid"
    );
    assert_eq!(
        parse_metrics_delta(
            &first,
            &second.replace("tokens_total 8", "tokens_total NaN")
        )
        .status,
        "invalid"
    );
    assert_eq!(
        parse_metrics_delta(&first, &format!("{second}{second}")).status,
        "invalid"
    );
    let incomplete = metrics(8, 8, 4, 2, &[2, 1]);
    assert_eq!(
        parse_metrics_delta(&first, &incomplete).accepted_by_position,
        None
    );
}

#[test]
fn lifetime_statistics_need_two_aligned_observations_and_must_not_be_summed() {
    let measured = parse_statistics_delta(STATS_0, STATS_1);
    assert_eq!(measured.attempts, Some(82));
    assert_eq!(measured.generated_sequences, Some(11));
    assert_eq!(measured.accepted_sequences, Some(11));
    assert_eq!(measured.draft_ms, Some(0.058));
    assert_eq!(measured.accept_ms, Some(35.897));
    assert_eq!(measured.verification_steps, None);
    let empty = parse_statistics_delta(STATS_1, STATS_2);
    assert_eq!(
        (empty.attempts, empty.generated, empty.acceptance),
        (Some(48), Some(0), None)
    );
    assert_eq!(parse_statistics_delta("", STATS_1).status, "unavailable");
    assert_eq!(parse_statistics_delta(STATS_0, STATS_2).status, "ambiguous");
    assert_eq!(parse_statistics_delta(STATS_2, STATS_0).status, "ambiguous");
    assert_eq!(
        parse_statistics_delta(STATS_0, &STATS_1.replace("ngram-simple", "ngram-mod")).status,
        "ambiguous"
    );
}

#[test]
fn reports_reconcile_when_they_agree_and_fail_closed_on_conflict() {
    let d = parse_exclusive(&format!("{PROMPT}{EVAL}{REPORT}{STATS_1}{RELEASE}"))
        .reconcile(parse_statistics_delta(STATS_0, STATS_1))
        .reconcile(parse_metrics_delta(
            &metrics(4, 0, 0, 0, &[]),
            &metrics(132, 320, 44, 11, &[11, 6, 6, 6, 6, 6, 3]),
        ));
    assert_eq!(d.status, "measured");
    assert_eq!(d.task_id, Some(7));
    assert_eq!(d.slot_id, Some(0));
    assert_eq!(d.acceptance, Some(0.1375));
    assert_eq!(d.mean_accepted_length, Some(4.0));
    assert_eq!(d.draft_ms, Some(0.058));
    assert!(d.contribution.is_none());
    let bad = d.reconcile(DraftStats::from_counts(321, 44, "metrics_delta"));
    assert_eq!(bad.status, "ambiguous");
    assert_eq!(bad.generated, None);
}

#[test]
fn require_whole_step_trace_before_publishing_sequence_level_distributions() {
    let log = "task 3 | accepted 1/3 draft tokens\ntask 3 | accepted 0/2 draft tokens\ntask 3 | draft acceptance = 0.2 (1 accepted / 5 generated)\n";
    let good = parse_exclusive(log);
    assert_eq!(good.steps.as_ref().unwrap().len(), 2);
    assert_eq!(good.accepted_by_position, Some(vec![1, 0, 0]));
    assert_eq!(good.accepted_length_histogram, Some(vec![1, 1]));
    assert_eq!(parse_exclusive(&log.replace("1/3", "1/2")).steps, None);
    assert_eq!(
        parse_exclusive(&log.replace("1/3 draft tokens", "1/3 draft tokens (restore checkpoint)"))
            .steps,
        None
    );
}

#[test]
fn exclusive_log_refuses_cross_slot_cancellation_restarts_and_malformed_counters() {
    for mixed in [
        format!("{PROMPT}{REPORT}{}", RELEASE.replace("task 7", "task 9")),
        format!("{PROMPT}{}", REPORT.replace("id  0", "id  1")),
        format!("{PROMPT}{START}{REPORT}"),
        format!("{PROMPT}{REPORT}{RELEASE}{PROMPT}"),
        format!("{REPORT}{REPORT}"),
        format!("{REPORT}cancel task, id_task = 99\n"),
        format!("msg=\"loaded runners\" count=2\nmsg=\"loaded runners\" count=1\n{REPORT}"),
    ] {
        let stats = parse_exclusive(&mixed);
        assert_eq!(stats.status, "ambiguous");
        assert!(stats.acceptance.is_none());
    }
    assert_eq!(
        parse_exclusive(&format!("{REPORT}cancel task, id_task = 7\n")).status,
        "cancelled"
    );
    assert_eq!(
        parse_exclusive(&REPORT.replace("44 accepted", "321 accepted")).status,
        "invalid"
    );
    assert_eq!(
        parse_exclusive(&REPORT.replace("0.13750", "NaN")).status,
        "invalid"
    );
    assert_eq!(
        parse_exclusive(&REPORT.replace("0.13750", "1.00000")).status,
        "invalid"
    );
    assert_eq!(
        parse_exclusive(&format!("logger printed prompt: {REPORT}")).status,
        "unavailable"
    );
    assert_eq!(
        parse_exclusive(&format!("{PROMPT}{EVAL}{RELEASE}")).status,
        "unavailable"
    );
    assert_eq!(parse_exclusive(&"x".repeat(65537)).status, "truncated");
    assert_eq!(
        parse_exclusive(&"x".repeat(2 * 1024 * 1024 + 1)).status,
        "truncated"
    );
}

#[test]
fn file_cursor_uses_new_bytes_only_and_checks_output_count_and_rotation() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("server.log");
    fs::write(&log, format!("{START}{STATS_0}")).unwrap();
    let cursor = DraftWindow::open(&log).unwrap();
    let append = |s: &str| {
        fs::OpenOptions::new()
            .append(true)
            .open(&log)
            .unwrap()
            .write_all(s.as_bytes())
            .unwrap()
    };
    append(&format!("{PROMPT}{EVAL}{REPORT}{STATS_1}{RELEASE}"));
    let d = cursor.finish(&log, Some(128));
    assert_eq!(d.confidence, "correlated");
    assert_eq!(d.generated_sequences, Some(11));
    assert_eq!(cursor.finish(&log, Some(127)).status, "ambiguous");
    assert_eq!(cursor.finish(&log, None).status, "unavailable");
    let after = DraftWindow::open(&log).unwrap();
    assert_eq!(after.finish(&log, Some(128)).status, "unavailable");
    append(&format!("{PROMPT}{EVAL}{STATS_2}{RELEASE}").replace("task 7", "task 94"));
    let empty = after.finish(&log, Some(128));
    assert_eq!(
        (empty.task_id, empty.generated, empty.acceptance),
        (Some(94), Some(0), None)
    );
    assert_eq!(cursor.finish(&log, Some(128)).status, "ambiguous");
    fs::write(&log, "new log\n".repeat(500)).unwrap();
    assert_eq!(after.finish(&log, Some(128)).status, "ambiguous");
    assert_eq!(
        after.finish(&dir.path().join("missing"), Some(128)).status,
        "unavailable"
    );
}

#[test]
fn live_rotation_with_identical_length_and_suffix_drops_the_old_runner() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    let mut parser = LogParser::default();
    let original = format!("{START}{PROMPT}{REPORT}{RELEASE}");
    fs::write(&path, &original).unwrap();
    parser.poll_file(&path);
    assert_eq!(
        parser
            .get_task(6000, 7)
            .unwrap()
            .drafts
            .as_ref()
            .unwrap()
            .accepted,
        Some(44)
    );
    fs::write(&path, original.replace("6000", "6001")).unwrap();
    parser.poll_file(&path);
    assert_eq!(parser.current_port, Some(6001));
    assert!(parser.get_task(6000, 7).is_none());
}

#[test]
fn interrupted_task_reuse_and_late_duplicate_stats_do_not_cross_requests() {
    let mut parser = LogParser::default();
    parser.ingest_chunk(&format!("{START}{PROMPT}{REPORT}{PROMPT}{REPORT}"));
    let t = parser.get_task(6000, 7).unwrap();
    assert_eq!(t.drafts.as_ref().unwrap().status, "ambiguous");
    assert_eq!(t.drafts.as_ref().unwrap().accepted, None);
    parser.ingest_chunk(&format!("{RELEASE}{PROMPT}{REPORT}{RELEASE}"));
    let t = parser.get_task(6000, 7).unwrap();
    assert_eq!(t.drafts.as_ref().unwrap().accepted, Some(44));
    let end = t.finished_observed_at.unwrap();
    let mut state = EngineState::new(FlightStore::in_memory());
    state.log_parser = parser;
    state.push_sortie(SortieRecord {
        task_id: Some(7),
        port: 6000,
        start: end + 100,
        slot_id: Some(0),
        ..Default::default()
    });
    let stale = &state.sorties[0];
    assert_eq!(stale.drafts.as_ref().unwrap().status, "ambiguous");
    assert_eq!(stale.drafts.as_ref().unwrap().accepted, None);
    assert!(!stale.exact);
}

#[test]
fn live_task_history_interleaves_slots_without_reusing_last_report() {
    let mut parser = LogParser::default();
    let second = PROMPT
        .replace("id  0", "id  1")
        .replace("task 7", "task 19");
    let second_release = RELEASE
        .replace("id  0", "id  1")
        .replace("task 7", "task 19");
    let third = PROMPT.replace("task 7", "task 23");
    parser.ingest_chunk(&format!(
        "{START}{PROMPT}{second}{REPORT}{second_release}{RELEASE}{third}"
    ));
    let tasks = parser.recent_tasks(6000, 12);
    assert_eq!(
        tasks.iter().map(|t| t.id).collect::<Vec<_>>(),
        vec![23, 19, 7]
    );
    assert_eq!(tasks[0].drafts.as_ref().unwrap().status, "unavailable");
    assert_eq!(tasks[1].slot_id, Some(1));
    assert_eq!(tasks[1].drafts.as_ref().unwrap().generated, None);
    assert_eq!(tasks[2].drafts.as_ref().unwrap().accepted, Some(44));
    assert_eq!(parser.get_load(6000).unwrap().draft_accepted, Some(44));
    assert_ne!(tasks[0].request_id, tasks[2].request_id);
    parser.ingest_chunk(&format!(
        "cancel task, id_task = 23\n{}",
        REPORT.replace("task 7", "task 23")
    ));
    let cancelled = parser.get_task(6000, 23).unwrap().drafts.as_ref().unwrap();
    assert_eq!(cancelled.status, "cancelled");
    assert_eq!(cancelled.generated, None);
    parser.ingest_chunk(&format!("{START}{PROMPT}"));
    let fresh = parser.get_task(6000, 7).unwrap();
    assert_ne!(fresh.request_id, tasks[2].request_id);
    assert_eq!(fresh.drafts.as_ref().unwrap().accepted, None);
    assert_eq!(parser.recent_tasks(6000, 12).len(), 1);
}

#[test]
fn single_slot_lifetime_delta_recovers_real_zero_without_contaminating_multislot() {
    for slots in [1, 2] {
        let mut parser = LogParser::default();
        let first = format!("{PROMPT}{EVAL}{STATS_0}{RELEASE}").replace("task 7", "task 0");
        let next = format!("{PROMPT}{EVAL}{STATS_2}{RELEASE}").replace("task 7", "task 94");
        parser.ingest_chunk(&format!("{START}srv load_model: initializing, n_slots = {slots}, n_ctx_slot = 2048\n{first}{PROMPT}{EVAL}{REPORT}{STATS_1}{RELEASE}{next}"));
        let d = |id| parser.get_task(6000, id).unwrap().drafts.as_ref().unwrap();
        assert_eq!(d(0).generated, None);
        assert_eq!(d(7).accepted, Some(44));
        assert_eq!(d(7).attempts, (slots == 1).then_some(82));
        assert_eq!(d(94).generated, (slots == 1).then_some(0));
        assert_eq!(d(94).acceptance, None);
    }
}

#[test]
fn native_parallel_log_requires_unique_slot_task_and_complete_matched_output() {
    let lane = |s: &str| s.replace("id  0", "id  1").replace("task 7", "task 19");
    let second = lane(
        "slot print_timing: id  0 | task 7 | draft acceptance = 1.0 ( 6 accepted / 6 generated)\n",
    );
    let log = format!(
        "{PROMPT}{}{EVAL}{REPORT}{}{second}{STATS_1}{}{RELEASE}{STATS_2}",
        lane(PROMPT),
        lane(EVAL),
        lane(RELEASE)
    );
    let d0 = parse_slot_interval(&log, 0, 7, 128);
    let d1 = parse_slot_interval(&log, 1, 19, 128);
    assert_eq!((d0.accepted, d0.generated), (Some(44), Some(320)));
    assert_eq!((d1.accepted, d1.generated), (Some(6), Some(6)));
    assert_eq!(d0.attempts, None);
    assert_eq!(d1.attempts, None);
    assert_eq!(parse_slot_interval(&log, 1, 7, 128).status, "ambiguous");
    assert_eq!(parse_slot_interval(&log, 1, 19, 127).status, "ambiguous");
    assert_eq!(parse_slot_interval(&log, -1, 19, 128).status, "unavailable");
    assert_eq!(parse_slot_interval(&log, 0, -1, 128).status, "unavailable");
    let reused = format!("{log}{}", PROMPT.replace("task 7", "task 17"));
    assert_eq!(parse_slot_interval(&reused, 0, 7, 128).status, "ambiguous");
    assert_eq!(
        parse_slot_interval(&format!("{START}{log}"), 1, 19, 128).status,
        "ambiguous"
    );
    assert_eq!(
        parse_slot_interval(&format!("{log}cancel task, id_task = 7\n"), 0, 7, 128).status,
        "cancelled"
    );
    assert_eq!(
        parse_slot_interval(&format!("{log}task 9 | cached n_tokens = 0\n"), 0, 7, 128).status,
        "ambiguous"
    );
    assert_eq!(
        parse_slot_interval(&log.replace(RELEASE, ""), 0, 7, 128).status,
        "unavailable"
    );
    let missing = parse_slot_interval(&log.replace(REPORT, ""), 0, 7, 128);
    assert_eq!(missing.status, "unavailable");
    assert_eq!(missing.task_id, Some(7));
    assert!(missing.generated.is_none());
}

#[test]
fn slot_conflicts_and_multi_runner_ambiguity_are_explicit() {
    let mut parser = LogParser::default();
    parser.ingest_chunk(&format!(
        "{START}{PROMPT}{}",
        REPORT.replace("id  0", "id  1")
    ));
    assert_eq!(
        parser
            .get_task(6000, 7)
            .unwrap()
            .drafts
            .as_ref()
            .unwrap()
            .status,
        "ambiguous"
    );
    parser.ingest_chunk(&format!(
        "{START}{PROMPT}msg=\"loaded runners\" count=2\n{REPORT}"
    ));
    assert_eq!(parser.draft_status(6000), "ambiguous");
    assert_eq!(
        parser
            .get_task(6000, 7)
            .unwrap()
            .drafts
            .as_ref()
            .unwrap()
            .status,
        "ambiguous"
    );
    assert_eq!(parser.get_load(6000).unwrap().draft_generated, None);
}

#[test]
fn live_sortie_enrichment_requires_matching_task_slot_and_port() {
    let mut state = EngineState::new(FlightStore::in_memory());
    state
        .log_parser
        .ingest_chunk(&format!("{START}{PROMPT}{EVAL}{REPORT}{RELEASE}"));
    for (port, slot, id) in [(6000, 0, 7), (6000, 1, 7), (6000, 1, 9), (6010, 0, 7)] {
        state.push_sortie(SortieRecord {
            port,
            slot_id: Some(slot),
            task_id: Some(id),
            ..Default::default()
        });
    }
    assert_eq!(state.sorties[3].drafts.as_ref().unwrap().accepted, Some(44));
    assert_eq!(state.sorties[3].decode_ms, Some(8597.68));
    assert_eq!(
        state.sorties[2].drafts.as_ref().unwrap().status,
        "ambiguous"
    );
    for record in state.sorties.iter().take(3) {
        assert!(record.drafts.as_ref().is_none_or(|d| d.generated.is_none()));
        assert!(!record.exact);
    }
}

#[test]
fn legacy_flight_and_new_recording_round_trip_without_raw_user_text() {
    let old: FlightRecord = serde_json::from_value(json!({"start":1})).unwrap();
    assert!(old.drafts.is_none());
    let old_task: TaskInfo = serde_json::from_value(json!({"id":3,"port":1234})).unwrap();
    assert!(old_task.drafts.is_none());
    let mut parser = LogParser::default();
    parser.ingest_chunk(&format!("{START}{PROMPT}slot operator(): id  0 | task 7 | prompt = private_prompt_do_not_store\n{REPORT}{RELEASE}"));
    let tasks = parser.recent_tasks(6000, 12);
    let flight = FlightRecord {
        request_id: Some("unique".into()),
        drafts: tasks[0].drafts.clone(),
        ..old
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("flights.jsonl");
    FlightStore::load(path.clone())
        .record(flight.clone())
        .unwrap();
    assert_eq!(FlightStore::load(path).list()[0].drafts, flight.drafts);
    let mut recorder = FlightRecorder::new(2);
    recorder.start(1);
    for t in [1, 2] {
        recorder.push(Snapshot {
            t,
            runners: vec![RunnerView {
                port: 6000,
                recent_tasks: tasks.clone(),
                ..Default::default()
            }],
            ..Default::default()
        });
    }
    let bundle = recorder.export_bundle(&[], std::slice::from_ref(&flight));
    assert!(bundle.frames[0]["runners"][0]["recentTasks"]["$ref"].is_string());
    let json = serde_json::to_string(&bundle).unwrap();
    assert!(!json.contains("private_prompt_do_not_store"));
    let file = dir.path().join("replay.json");
    fs::write(&file, json).unwrap();
    let loaded = LoadedRecording::from_file(&file).unwrap();
    assert_eq!(loaded.flights[0].drafts, flight.drafts);
    assert_eq!(
        loaded.frames[1].runners[0].recent_tasks[0].drafts,
        flight.drafts
    );
    assert_eq!(
        loaded.shifted_frame(0, 100).runners[0].recent_tasks[0].observed_at,
        tasks[0].observed_at.map(|t| t + 100)
    );
}

#[test]
fn replay_hides_conflicting_counter_and_identity_metadata_but_keeps_other_timings() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("damaged.json");
    let mut wrong = DraftStats::from_counts(4, 2, "task_log");
    wrong.task_id = Some(12);
    let mut impossible = wrong.clone();
    impossible.acceptance = Some(1.);
    let snap = Snapshot {
        runners: vec![RunnerView {
            port: 6000,
            recent_tasks: vec![TaskInfo {
                id: 13,
                port: 6000,
                drafts: Some(wrong),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    let replay = json!({"recordedAt":"2026-12-20T00:00:00Z","frames":[snap],
        "flights":[{"start":7,"ttft":0.5,"drafts":impossible}]});
    fs::write(&file, serde_json::to_vec(&replay).unwrap()).unwrap();
    let loaded = LoadedRecording::from_file(&file).unwrap();
    assert_eq!(loaded.flights[0].ttft, Some(0.5));
    assert_eq!(loaded.flights[0].drafts.as_ref().unwrap().status, "invalid");
    let task = &loaded.frames[0].runners[0].recent_tasks[0];
    assert_eq!(task.drafts.as_ref().unwrap().status, "ambiguous");
    assert_eq!(task.drafts.as_ref().unwrap().accepted, None);
}

#[test]
fn real_restored_checkpoint_disagrees_with_runner_statistics() {
    let v: Value =
        serde_json::from_str(include_str!("fixtures/ollama-0.40.21-ornith.json")).unwrap();
    let log = v["log"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    let task = parse_exclusive(&log);
    let delta = parse_statistics_delta(v["prior"].as_str().unwrap(), &log);
    assert_eq!((task.accepted, task.generated), (Some(34), Some(48)));
    assert_eq!((delta.accepted, delta.generated), (Some(35), Some(48)));
    assert!(
        task.steps.is_none(),
        "checkpoint replay is not a second draft"
    );
    let evidence = task.reconcile(delta);
    assert_eq!(evidence.status, "ambiguous");
    assert_eq!(evidence.reason.as_deref(), Some("counter_disagreement"));
    assert!(evidence.acceptance.is_none());
}

/// Run with cargo test --release --test drafts parser_burst -- --nocapture.
/// The invariant is bounded retention, not a machine-specific speed threshold.
#[test]
fn parser_burst_is_bounded() {
    let mut parser = LogParser::default();
    parser.ingest_chunk(START);
    parser.ingest_chunk(&format!("{PROMPT}{REPORT}{RELEASE}"));
    let source = format!("{PROMPT}{EVAL}{REPORT}{RELEASE}");
    let count = if cfg!(debug_assertions) { 750 } else { 20_000 };
    let start = Instant::now();
    for i in 1..=count {
        parser.ingest_chunk(&source.replace("task 7", &format!("task {i}")));
    }
    let elapsed = start.elapsed().as_secs_f64();
    eprintln!(
        "{} task lines in {:.3} s, {:.0} tasks/s including fixture formatting",
        count * 5,
        elapsed,
        f64::from(count) / elapsed
    );
    assert!(parser.tasks.len() <= 500);
    assert_eq!(parser.recent_tasks(6000, 12).len(), 12);
    assert_eq!(
        parser
            .get_task(6000, i64::from(count))
            .unwrap()
            .drafts
            .as_ref()
            .unwrap()
            .generated,
        Some(320)
    );
}
