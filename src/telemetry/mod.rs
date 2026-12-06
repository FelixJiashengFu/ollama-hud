pub mod gpu;
pub mod ollama;
pub mod system;

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::time::sleep;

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
    {
        let st = Arc::clone(&state);
        tokio::spawn(async move { tail_log_loop(st).await });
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
    let speed = if speed.is_finite() && speed > 0.05 {
        speed
    } else {
        1.0
    };
    {
        let st = Arc::clone(&state);
        tokio::spawn(async move {
            let rec0 = recording.frames[0].t;
            let dur = recording.duration_ms();
            let start_wall = Utc::now().timestamp_millis();
            let mut last_lap: i64 = -1;
            let mut last_idx: Option<usize> = None;

            loop {
                let now = Utc::now().timestamp_millis();
                let elapsed = ((now - start_wall) as f64 * speed) as i64;
                let lap = elapsed / dur;
                let within = elapsed % dur;
                let off = start_wall + ((lap * dur) as f64 / speed) as i64 - rec0;

                if lap != last_lap {
                    last_lap = lap;
                    last_idx = None;
                    let mut inner = st.inner.write().expect("state lock");
                    if lap == 0 {
                        inner.history.clear();
                        for p in &recording.history {
                            if p.t < rec0 {
                                let mut shifted = p.clone();
                                shifted.t += off;
                                inner.history.push_back(shifted);
                            }
                        }
                    }
                    for f in &recording.flights {
                        let mut sf = f.clone();
                        sf.start += off;
                        if let Some(e) = &mut sf.end {
                            *e += off;
                        }
                        inner.flight_store.record(sf);
                    }
                }

                let mut i = last_idx.unwrap_or(0);
                while i + 1 < recording.frames.len()
                    && (recording.frames[i + 1].t - rec0) <= within
                {
                    i += 1;
                }
                if last_idx != Some(i) {
                    last_idx = Some(i);
                    let shifted = recording.shifted_frame(i, off);
                    let mut inner = st.inner.write().expect("state lock");
                    if let Some(h) = &shifted.hist
                        && inner.history.back().is_none_or(|b| h.t > b.t)
                    {
                        inner.history.push_back(h.clone());
                        while inner.history.len() > crate::state::HISTORY_LEN {
                            inner.history.pop_front();
                        }
                    }
                    inner.replay_snap = Some(shifted);
                }

                sleep(Duration::from_millis(120)).await;
            }
        });
    }
    spawn_broadcaster(state, push_ms);
}

fn spawn_broadcaster(state: Arc<AppState>, push_ms: u64) {
    let interval = Duration::from_millis(push_ms.max(50));
    tokio::spawn(async move {
        loop {
            sleep(interval).await;
            let snap = state.build_snapshot();
            {
                let mut inner = state.inner.write().expect("state lock");
                if inner.recorder.is_active() {
                    inner.recorder.push(snap.clone());
                }
            }
            if state.tx.receiver_count() > 0
                && let Ok(json) = serde_json::to_string(&snap)
            {
                let _ = state.tx.send(json);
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
            inner.log_parser.poll_file(&path);
        })
        .await;
        sleep(Duration::from_millis(500)).await;
    }
}
