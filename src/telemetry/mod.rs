pub mod gpu;
pub mod ollama;
pub mod system;

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::time::{MissedTickBehavior, sleep};

use crate::recorder::LoadedRecording;
use crate::state::AppState;

/// Spawns all live telemetry background collectors + history/SSE loops.
pub fn spawn_live_collectors(state: Arc<AppState>, push_ms: u64) {
    // 1. Ollama API poller
    {
        let st = Arc::clone(&state);
        tokio::spawn(async move { ollama::poll_ollama(st).await });
    }
    // 2. server.log incremental tailer
    if crate::request::matching_log(&state) {
        let st = Arc::clone(&state);
        tokio::spawn(async move { tail_log_loop(st).await });
    } else if state.ollama_local {
        state.inner.write().expect("state lock").log_parser.err =
            Some("Custom Ollama endpoint requires its matching --log path".into());
    }
    // 3. Multi-vendor GPU collector (NVIDIA / AMD ROCm / Apple Silicon Metal)
    {
        let st = Arc::clone(&state);
        tokio::spawn(async move { gpu::run_gpu_collector(st).await });
    }
    // 4. Cross-platform OS system & process collector
    {
        let st = Arc::clone(&state);
        tokio::spawn(async move { system::run_system_collector(st).await });
    }
    // 5. History sampler + sortie log enricher (1 Hz)
    {
        let st = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                sleep(Duration::from_secs(1)).await;
                let mut inner = st.inner.write().expect("state lock");
                inner.enrich_sorties();
                inner.sample_history();
            }
        });
    }
    // 6. Snapshot SSE broadcaster + black-box recorder tap
    spawn_broadcaster(state, push_ms);
}

/// Spawns the offline replay driver feeding the same AppState & SSE channel.
pub fn spawn_replay_driver(
    state: Arc<AppState>,
    recording: LoadedRecording,
    speed: f64,
    push_ms: u64,
) {
    state.inner.write().expect("state lock").load_replay(
        recording,
        speed,
        Utc::now().timestamp_millis(),
    );
    let st = Arc::clone(&state);
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(Duration::from_millis(50));
        timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            timer.tick().await;
            let mut inner = st.inner.write().expect("state lock");
            if inner.playback.as_ref().is_some_and(|p| !p.status.paused) {
                inner.advance_replay(std::time::Instant::now(), None);
            }
        }
    });
    spawn_broadcaster(state, push_ms);
}

fn spawn_broadcaster(state: Arc<AppState>, push_ms: u64) {
    let period = Duration::from_millis(push_ms.max(50));
    tokio::spawn(async move {
        let mut timer = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
        timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut last_key = None;
        loop {
            let scheduled = tokio::select! {
                _ = timer.tick() => true,
                _ = state.replay_changed.notified() => false,
            };
            let (snap, publish, record) = {
                let inner = state.inner.read().expect("state lock");
                let record = scheduled && inner.recorder.is_active();
                let key = inner.playback.as_ref().map(|p| {
                    let s = p.status;
                    (s.epoch, s.frame, s.revision)
                });
                let publish = state.tx.receiver_count() > 0 && (key.is_none() || key != last_key);
                // A new subscriber receives its own initial snapshot immediately.
                // Do not resend a stationary frame when the first viewer joins.
                last_key = key;
                if !publish && !record {
                    continue;
                }
                (
                    state.snapshot_from(&inner, Utc::now().timestamp_millis()),
                    publish,
                    record,
                )
            };
            if publish && let Ok(json) = serde_json::to_string(&snap) {
                let _ = state.tx.send(Arc::from(json));
            }
            if record {
                state.inner.write().expect("state lock").recorder.push(snap);
            }
        }
    });
}

async fn tail_log_loop(state: Arc<AppState>) {
    loop {
        let path = state.log_path.clone();
        let st = Arc::clone(&state);
        let _ = tokio::task::spawn_blocking(move || {
            let mut inner = st.inner.write().expect("state lock");
            let observed: Vec<_> = inner
                .runners
                .values()
                .filter(|r| r.pid != 0)
                .map(|r| (r.pid, r.port))
                .collect();
            inner.log_parser.observe_runners(&observed);
            inner.log_parser.poll_file(&path);
        })
        .await;
        sleep(Duration::from_millis(500)).await;
    }
}
