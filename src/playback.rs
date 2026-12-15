//! A shared recording clock for Web, terminal and snapshot clients.
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::models::{HistoryPoint, Snapshot};
use crate::recorder::LoadedRecording;
use crate::state::{EngineState, HISTORY_LEN};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackStatus {
    pub position_ms: i64,
    pub duration_ms: i64,
    pub speed: f64,
    pub paused: bool,
    pub frame: usize,
    /// Changes on discontinuities, including seeks and loop boundaries.
    pub epoch: u64,
    pub revision: u64,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlaybackCommand {
    pub position_ms: Option<i64>,
    pub speed: Option<f64>,
    pub paused: Option<bool>,
}

pub struct Playback {
    recording: LoadedRecording,
    offset: i64,
    anchor: Instant,
    origin_ms: i64,
    history: Vec<HistoryPoint>,
    pub status: PlaybackStatus,
}

impl Playback {
    pub fn trace(&self) -> Vec<(i64, f64)> {
        let start = self.recording.frames[0].t;
        self.recording
            .frames
            .iter()
            .map(|s| (s.t.saturating_sub(start), decode_rate(s)))
            .collect()
    }

    fn update(&mut self, now: Instant, command: Option<PlaybackCommand>) -> bool {
        let s = &mut self.status;
        let previous = (s.frame, s.epoch, s.revision);
        let elapsed = if s.paused {
            0
        } else {
            (now.duration_since(self.anchor).as_secs_f64() * 1000.0 * s.speed) as i64
        };
        s.position_ms = self.origin_ms.saturating_add(elapsed);
        if s.position_ms >= s.duration_ms {
            s.position_ms %= s.duration_ms;
            s.epoch = s.epoch.wrapping_add(1);
            self.origin_ms = s.position_ms;
            self.anchor = now;
        }
        if let Some(cmd) = command {
            if let Some(ms) = cmd.position_ms {
                s.position_ms = ms;
                s.epoch = s.epoch.wrapping_add(1);
            }
            s.speed = cmd.speed.unwrap_or(s.speed);
            s.paused = cmd.paused.unwrap_or(s.paused);
            self.origin_ms = s.position_ms;
            self.anchor = now;
            s.revision = s.revision.wrapping_add(1);
        }
        let frames = &self.recording.frames;
        let target = frames[0].t.saturating_add(s.position_ms);
        s.frame = frames.partition_point(|f| f.t <= target).saturating_sub(1);
        previous != (s.frame, s.epoch, s.revision)
    }
}

fn decode_rate(frame: &Snapshot) -> f64 {
    frame
        .runners
        .iter()
        .find(|r| Some(r.pid) == frame.active_pid && r.processing)
        .or_else(|| frame.runners.iter().find(|r| r.processing))
        .filter(|r| r.slot_ok && r.phase == "decode")
        .map_or(0.0, |r| r.rate.max(0.0))
}

impl EngineState {
    pub fn load_replay(&mut self, mut recording: LoadedRecording, speed: f64, wall_ms: i64) {
        let Some(first) = recording.frames.first() else {
            return;
        };
        // One offset for the entire session keeps flight IDs, graphs, and frame times
        // aligned even after scrubbing backwards or changing playback speed.
        let offset = wall_ms.saturating_sub(first.t);
        for mut flight in recording.flights.drain(..) {
            flight.start = flight.start.saturating_add(offset);
            flight.end = flight.end.map(|t| t.saturating_add(offset));
            if let Err(e) = self.flight_store.record(flight) {
                tracing::warn!(error = %e, "could not load recorded flight");
            }
        }
        let mut history = std::mem::take(&mut recording.history);
        history.extend(recording.frames.iter().filter_map(|s| s.hist.clone()));
        history.sort_by_key(|p| p.t);
        history.dedup_by_key(|p| p.t);
        for p in &mut history {
            p.t = p.t.saturating_add(offset);
        }
        let status = PlaybackStatus {
            speed: if speed.is_finite() && speed > 0.05 {
                speed
            } else {
                1.0
            },
            duration_ms: recording.duration_ms(),
            ..Default::default()
        };
        self.playback = Some(Playback {
            recording,
            offset,
            history,
            anchor: Instant::now(),
            origin_ms: 0,
            status,
        });
        self.advance_replay(Instant::now(), None);
    }

    pub fn advance_replay(&mut self, now: Instant, command: Option<PlaybackCommand>) {
        let Some(player) = self.playback.as_mut() else {
            return;
        };
        let old = player.status;
        if !player.update(now, command) && self.replay_snap.is_some() {
            return;
        }
        let status = player.status;
        let frame = player.recording.shifted_frame(status.frame, player.offset);
        let end = player.history.partition_point(|p| p.t <= frame.t);
        if old.epoch != status.epoch || self.replay_snap.is_none() {
            self.history.clear();
        }
        let window = &player.history[end.saturating_sub(HISTORY_LEN)..end];
        let start = self
            .history
            .back()
            .map_or(0, |last| window.partition_point(|p| p.t <= last.t));
        self.history.extend(window[start..].iter().cloned());
        self.history
            .drain(..self.history.len().saturating_sub(HISTORY_LEN));
        self.replay_snap = Some(frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::FlightStore;
    use std::time::Duration;

    #[test]
    fn seeks_pause_speed_and_wrap_keep_history_in_recorded_time() {
        let mut state = EngineState::new(FlightStore::in_memory());
        let mut rec = LoadedRecording {
            recorded_at: String::new(),
            frames: vec![],
            history: vec![],
            flights: vec![],
        };
        for t in [100, 1100, 2100, 3100] {
            rec.frames.push(Snapshot {
                t,
                hist: Some(HistoryPoint {
                    t,
                    ..Default::default()
                }),
                ..Default::default()
            });
        }
        state.load_replay(rec, 1.0, 5000);
        let origin = state.playback.as_ref().unwrap().anchor;
        let tick = |ms| origin + Duration::from_millis(ms);
        state.advance_replay(
            tick(2500),
            Some(PlaybackCommand {
                paused: Some(true),
                ..Default::default()
            }),
        );
        state.advance_replay(tick(5000), None);
        assert_eq!(state.history.len(), 3);
        assert_eq!(state.replay_snap.as_ref().unwrap().t, 7000);
        state.advance_replay(
            tick(5100),
            Some(PlaybackCommand {
                position_ms: Some(200),
                paused: Some(false),
                speed: Some(2.0),
            }),
        );
        assert_eq!(state.history.len(), 1);
        state.advance_replay(tick(6500), None);
        assert_eq!(state.history.len(), 4);
        state.advance_replay(tick(7100), None);
        assert_eq!(state.history.len(), 1);
        assert_eq!(state.history[0].t, 5000);
        assert_eq!(state.playback.as_ref().unwrap().status.epoch, 2);
    }
}
