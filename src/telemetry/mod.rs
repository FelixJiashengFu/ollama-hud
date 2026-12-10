pub mod gpu;
pub mod ollama;
pub mod system;

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::time::{Instant, sleep};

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
    if state.ollama_local {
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
            let Some(first) = recording.frames.first() else {
                return;
            };
            let rec0 = first.t;
            let dur = recording.duration_ms();
            let start_wall = Utc::now().timestamp_millis();
            let clock = Instant::now();
            let mut last_position = None;

            {
                let mut inner = st.inner.write().expect("state lock");
                let base_shift = start_wall.saturating_sub(rec0);
                for mut flight in recording.flights.iter().cloned() {
                    flight.start = flight.start.saturating_add(base_shift);
                    flight.end = flight.end.map(|end| end.saturating_add(base_shift));
                    if let Err(e) = inner.flight_store.record(flight) {
                        tracing::warn!(error = %e, "could not load recorded flight");
                    }
                }
            }

            loop {
                let elapsed = (clock.elapsed().as_secs_f64() * 1000.0 * speed) as i64;
                let lap = elapsed / dur;
                let within = elapsed % dur;
                let off = start_wall
                    .saturating_add(((lap * dur) as f64 / speed) as i64)
                    .saturating_sub(rec0);
                let index = recording
                    .frames
                    .partition_point(|frame| frame.t.saturating_sub(rec0) <= within)
                    .saturating_sub(1);
                if last_position != Some((lap, index)) {
                    let new_lap = last_position.is_none_or(|(previous_lap, _)| previous_lap != lap);
                    last_position = Some((lap, index));
                    let shifted = recording.shifted_frame(index, off);
                    let mut inner = st.inner.write().expect("state lock");
                    if new_lap {
                        inner.history = recording
                            .history
                            .iter()
                            .rev()
                            .filter(|p| p.t < rec0)
                            .take(crate::state::HISTORY_LEN)
                            .map(|p| {
                                let mut shifted = p.clone();
                                shifted.t = shifted.t.saturating_add(off);
                                shifted
                            })
                            .collect();
                        inner.history.make_contiguous().reverse();
                    }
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
            let observed: Vec<_> = inner
                .runners
                .values()
                .filter(|r| r.pid != 0)
                .map(|r| r.port)
                .collect();
            inner.log_parser.set_observed_ports(observed.into_iter());
            inner.log_parser.poll_file(&path);
        })
        .await;
        sleep(Duration::from_millis(500)).await;
    }
}
