use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Instant;

use chrono::Utc;
use serde_json::Value;
use tokio::sync::broadcast;

use crate::energy::EnergyTracker;
use crate::log_parser::LogParser;
use crate::models::{
    ActiveSortieView, EngineMeta, FlightRecord, GpuInfo, HistoryPoint, LinkStatus, LogStatus,
    ProcessTelemetryWire, RunnerView, Snapshot, SortieRecord, SystemTelemetry,
};
use crate::recorder::FlightRecorder;
use crate::storage::FlightStore;

pub const HISTORY_LEN: usize = 600;
const MAX_SORTIES: usize = 40;
const MAX_RECORD_FRAMES: usize = 7200; // ~30 min at 250ms

#[derive(Debug, Clone)]
pub struct ActiveSortie {
    pub t0: i64,
    pub task_id: Option<i64>,
    pub slot_id: Option<i64>,
    pub t_first: Option<i64>,
    pub dec_first: u64,
    pub t_last: i64,
    pub pp_rate: Option<f64>,
    pub partial: bool,
    pub shifted: bool,
    pub e0_gpu_j: f64,
    pub e0_cpu_j: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct RunnerTrack {
    pub(crate) generation: Arc<()>,
    pub(crate) started: Option<String>,
    pub slot_count: Option<usize>,
    pub slot_speculative: Option<bool>,
    pub pid: u32,
    pub port: u16,
    pub cmd: String,
    pub flags: BTreeMap<String, Value>,
    pub model_blob: Option<String>,
    pub props: Option<Value>,
    pub meta: Option<Value>,
    pub slot_ok: bool,
    pub n_ctx: Option<u64>,
    pub params: Option<Value>,
    pub processing: bool,
    pub phase: String,
    pub ctx_used: u64,
    pub prompt_tokens: u64,
    pub cached: u64,
    pub decoded: u64,
    pub rate: f64,
    pub peak: f64,
    pub last_decoded: u64,
    pub last_t: i64,
    pub sortie: Option<ActiveSortie>,
}

impl RunnerTrack {
    pub fn new(pid: u32, port: u16, cmd: String) -> Self {
        let flags = parse_flags(&cmd);
        let model_blob = flags
            .get("--model")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        Self {
            generation: Arc::new(()),
            started: None,
            slot_count: None,
            slot_speculative: None,
            pid,
            port,
            cmd,
            flags,
            model_blob,
            props: None,
            meta: None,
            slot_ok: false,
            n_ctx: None,
            params: None,
            processing: false,
            phase: "idle".to_string(),
            ctx_used: 0,
            prompt_tokens: 0,
            cached: 0,
            decoded: 0,
            rate: 0.0,
            peak: 0.0,
            last_decoded: 0,
            last_t: 0,
            sortie: None,
        }
    }
}

pub struct EngineState {
    pub link: LinkStatus,
    pub models: Vec<Value>,
    pub tags: HashMap<String, u64>,
    pub show_cache: HashMap<String, Value>,
    pub gpus: BTreeMap<usize, GpuInfo>,
    pub gpu_err: Option<String>,
    pub sys: Option<SystemTelemetry>,
    pub sys_err: Option<String>,
    pub runners: HashMap<u32, RunnerTrack>,
    pub sorties: VecDeque<SortieRecord>,
    pub history: VecDeque<HistoryPoint>,
    pub energy: EnergyTracker,
    pub log_parser: LogParser,
    pub recorder: FlightRecorder,
    pub flight_store: FlightStore,
    pub replay_snap: Option<Snapshot>,
    pub playback: Option<crate::playback::Playback>,
}

impl EngineState {
    pub fn new(flight_store: FlightStore) -> Self {
        Self {
            link: LinkStatus::default(),
            models: Vec::new(),
            tags: HashMap::new(),
            show_cache: HashMap::new(),
            gpus: BTreeMap::new(),
            gpu_err: None,
            sys: None,
            sys_err: None,
            runners: HashMap::new(),
            sorties: VecDeque::new(),
            history: VecDeque::new(),
            energy: EnergyTracker::default(),
            log_parser: LogParser::default(),
            recorder: FlightRecorder::new(MAX_RECORD_FRAMES),
            flight_store,
            replay_snap: None,
            playback: None,
        }
    }

    pub fn enrich_sorties(&mut self) {
        for so in &mut self.sorties {
            if so.is_final == Some(true)
                || so.drafts.as_ref().is_some_and(|d| d.status == "ambiguous")
            {
                continue;
            }
            if self.log_parser.draft_status(so.port) == "ambiguous" {
                so.drafts = Some(crate::drafts::DraftStats::missing(
                    "ambiguous",
                    "multiple_runners",
                ));
                continue;
            }
            if self
                .log_parser
                .get_load(so.port)
                .and_then(|load| load.started_at)
                .is_some_and(|started_at| so.start < started_at)
            {
                continue;
            }
            if let Some(load) = self.log_parser.get_load_mut(so.port)
                && let (Some(started_at), Some(load_sec)) = (load.started_at, load.load_seconds)
            {
                let claimed_ok = load
                    .load_claimed_by
                    .as_deref()
                    .is_none_or(|c| c == so.id.as_str());
                let load_done = started_at.saturating_add((load_sec * 1000.0) as i64);
                if claimed_ok && so.start.saturating_sub(load_done) < 5000 {
                    so.load = Some(load_sec);
                    load.load_claimed_by = Some(so.id.clone());
                }
            }

            let Some(task_id) = so.task_id else {
                continue;
            };
            let Some(t) = self.log_parser.get_task(so.port, task_id).cloned() else {
                continue;
            };
            if t.finished_observed_at.is_some_and(|time| time < so.start)
                || so
                    .log_request_id
                    .as_ref()
                    .zip(t.request_id.as_ref())
                    .is_some_and(|(a, b)| a != b)
            {
                so.drafts = Some(crate::drafts::DraftStats::missing(
                    "ambiguous",
                    "stale_task",
                ));
                continue;
            }
            if so.slot_id.zip(t.slot_id).is_some_and(|(a, b)| a != b) {
                so.drafts = Some(crate::drafts::DraftStats::missing(
                    "ambiguous",
                    "slot_mismatch",
                ));
                continue;
            }
            so.slot_id = so.slot_id.or(t.slot_id);
            so.n_ctx = t.ctx.or(so.n_ctx);
            so.log_request_id = t.request_id;
            so.drafts = t.drafts;
            if let Some(pt) = t.prompt_tokens {
                so.prompt_tokens = pt;
            }
            if let Some(c) = t.cached {
                so.cached = c;
            }
            if t.reprocess == Some(true) {
                so.reprocess = Some(true);
            }
            if let (Some(pp_ms), Some(pp_tok)) = (t.pp_ms, t.pp_tokens)
                && pp_tok > 0
                && pp_ms > 0.0
            {
                so.processed = Some(pp_tok);
                so.prefill_ms = Some(pp_ms);
                so.pp_rate = Some(pp_tok as f64 / (pp_ms / 1000.0));
            }
            if let (Some(tg_ms), Some(tg_tok)) = (t.tg_ms, t.tg_tokens)
                && tg_tok > 0
                && tg_ms > 0.0
            {
                so.decoded = tg_tok;
                so.decode_ms = Some(tg_ms);
                so.tg_rate = Some(tg_tok as f64 / (tg_ms / 1000.0));
                so.tpot_ms = Some(tg_ms / tg_tok as f64);
            }
            if let Some(total_ms) = t.total_ms {
                so.runner_ms = Some(total_ms);
            }
            if t.truncated == Some(true) {
                so.truncated = true;
            }
            if t.cancelled == Some(true) {
                so.cancelled = Some(true);
            }
            so.exact = so.prefill_ms.is_some() || so.decode_ms.is_some();
            if t.final_tokens.is_some() || t.cancelled == Some(true) {
                so.is_final = Some(true);
            }
        }
    }

    pub fn sample_history(&mut self) {
        let now = Utc::now().timestamp_millis();
        let active_processing = self
            .runners
            .values()
            .filter(|r| r.processing)
            .min_by_key(|r| r.pid);
        let active = active_processing.or_else(|| self.runners.values().min_by_key(|r| r.pid));

        let gpus: Vec<&GpuInfo> = self.gpus.values().collect();
        let g0 = gpus.first().copied();
        let runner_proc = self.sys.as_ref().and_then(|s| {
            let pid = active?.pid;
            s.procs.iter().find(|p| p.pid == pid)
        });
        let mem_used_pct = self.sys.as_ref().and_then(|s| {
            if s.mem.total > 0 {
                let used = s.mem.total.saturating_sub(s.mem.avail) as f64;
                Some((used / s.mem.total as f64 * 1000.0).round() / 10.0)
            } else {
                None
            }
        });
        let gpu_pwr = if !gpus.is_empty() && gpus.iter().any(|g| g.power.is_some()) {
            Some(gpus.iter().filter_map(|g| g.power).sum::<f64>())
        } else {
            None
        };
        let cpu_pwr = self.sys.as_ref().and_then(|s| s.cpu.power);
        let tot_pwr = if gpu_pwr.is_some() || cpu_pwr.is_some() {
            Some(((gpu_pwr.unwrap_or(0.0) + cpu_pwr.unwrap_or(0.0)) * 10.0).round() / 10.0)
        } else {
            None
        };

        let pt = HistoryPoint {
            t: now,
            tps: active_processing
                .map(|r| (r.rate * 100.0).round() / 100.0)
                .unwrap_or(0.0),
            gpu: g0.and_then(|g| g.util),
            mem_util: g0.and_then(|g| g.mem_util),
            cpu: self.sys.as_ref().map(|s| s.cpu.total),
            rcpu: runner_proc.map(|p| p.cpu),
            vram: g0.and_then(|g| g.mem_used),
            pwr: gpu_pwr.map(|v| (v * 100.0).round() / 100.0),
            cpu_pwr: cpu_pwr.map(|v| (v * 10.0).round() / 10.0),
            tot_pwr,
            temp: g0.and_then(|g| g.temp),
            ram: mem_used_pct,
            hard: self
                .sys
                .as_ref()
                .and_then(|s| s.mem.hard_faults)
                .map(|v| v.round() as i64),
        };
        self.history.push_back(pt);
        while self.history.len() > HISTORY_LEN {
            self.history.pop_front();
        }
    }

    pub fn push_sortie(&mut self, mut rec: SortieRecord) {
        if rec.model.is_none() && self.models.len() == 1 {
            rec.model = self
                .models
                .first()
                .and_then(|m| m.get("name"))
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
        }
        self.sorties.push_front(rec);
        while self.sorties.len() > MAX_SORTIES {
            self.sorties.pop_back();
        }
        self.enrich_sorties();
    }
}

pub struct AppState {
    pub lab: Arc<crate::lab::Lab>,
    pub lab_io: Arc<tokio::sync::Semaphore>,
    pub inner: Arc<RwLock<EngineState>>,
    pub tx: broadcast::Sender<Arc<str>>,
    pub replay_changed: tokio::sync::Notify,
    pub batch_slots: Arc<tokio::sync::Semaphore>,
    pub export_slots: Arc<tokio::sync::Semaphore>,
    pub http: reqwest::Client,
    pub ollama_url: String,
    pub ollama_local: bool,
    /// Only set by launch, while it owns a live Ollama service. An attached
    /// endpoint has no trusted root process and retains host-wide discovery.
    pub private_ollama_pid: Option<u32>,
    pub log_path: PathBuf,
    pub(crate) draft_reader: crate::request::ReaderCache,
    pub lan: bool,
    pub access_key: String,
    pub port: AtomicU16,
    pub ui_html: String,
    pub replay_mode: bool,
    pub started_at: Instant,
}

impl AppState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        ollama_url: String,
        log_path: PathBuf,
        lan: bool,
        access_key: String,
        ui_html: String,
        replay_mode: bool,
        flight_store: FlightStore,
    ) -> Arc<Self> {
        let (tx, _) = broadcast::channel(64);
        let http = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(std::time::Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .pool_idle_timeout(std::time::Duration::from_secs(30))
            .build()
            .expect("reqwest client");
        let ollama_local = reqwest::Url::parse(&ollama_url).is_ok_and(|url| {
            url.host_str().is_some_and(|host| {
                host.trim_end_matches('.').eq_ignore_ascii_case("localhost")
                    || host
                        .trim_matches(['[', ']'])
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.to_canonical().is_loopback())
            })
        });
        let lab = crate::lab::Lab::new(
            flight_store
                .root()
                .unwrap_or_else(crate::cli::default_data_dir),
            ollama_url.clone(),
        );
        Arc::new(Self {
            lab,
            lab_io: Arc::new(tokio::sync::Semaphore::new(2)),
            inner: Arc::new(RwLock::new(EngineState::new(flight_store))),
            tx,
            replay_changed: tokio::sync::Notify::new(),
            batch_slots: Arc::new(tokio::sync::Semaphore::new(1)),
            export_slots: Arc::new(tokio::sync::Semaphore::new(1)),
            http,
            ollama_url,
            ollama_local,
            private_ollama_pid: None,
            log_path,
            draft_reader: Default::default(),
            lan,
            access_key,
            port: AtomicU16::new(8765),
            ui_html,
            replay_mode,
            started_at: Instant::now(),
        })
    }

    pub fn build_snapshot(&self) -> Snapshot {
        let now = Utc::now().timestamp_millis();
        let st = self.inner.read().expect("state lock");
        self.snapshot_from(&st, now)
    }

    pub(crate) fn snapshot_from(&self, st: &EngineState, now: i64) -> Snapshot {
        if let Some(replay) = &st.replay_snap {
            let mut s = replay.clone();
            s.engine = Some(self.engine_meta(st, now));
            return s;
        }

        let mut runners: Vec<RunnerView> = st
            .runners
            .values()
            .map(|r| {
                let task = r
                    .sortie
                    .as_ref()
                    .filter(|_| r.processing && st.log_parser.draft_status(r.port) == "tracking")
                    .and_then(|so| {
                        st.log_parser.get_task(r.port, so.task_id?).filter(|t| {
                            t.finished_observed_at.is_none()
                                && so.slot_id.zip(t.slot_id).is_none_or(|(a, b)| a == b)
                        })
                    })
                    .cloned();
                RunnerView {
                    pid: r.pid,
                    port: r.port,
                    cmd: r.cmd.clone(),
                    flags: r.flags.clone(),
                    model_blob: r.model_blob.clone(),
                    props: r.props.clone(),
                    meta: r.meta.clone(),
                    slot_ok: r.slot_ok,
                    slot_count: r.slot_count,
                    slot_speculative: r.slot_speculative,
                    n_ctx: r.n_ctx,
                    params: r.params.clone(),
                    processing: r.processing,
                    phase: r.phase.clone(),
                    ctx_used: r.ctx_used,
                    prompt_tokens: r.prompt_tokens,
                    cached: r.cached,
                    decoded: r.decoded,
                    rate: r.rate,
                    peak: r.peak,
                    sortie: r.sortie.as_ref().map(|so| ActiveSortieView {
                        t0: so.t0,
                        t_first: so.t_first,
                        pp_rate: so.pp_rate,
                        task_id: so.task_id,
                        shifted: so.shifted,
                    }),
                    task,
                    recent_tasks: st.log_parser.recent_tasks(r.port, 12),
                    draft_status: Some(st.log_parser.draft_status(r.port).into()),
                    load: st.log_parser.get_load(r.port).cloned(),
                }
            })
            .collect();
        runners.sort_by_key(|r| r.pid);

        let active_pid = runners
            .iter()
            .find(|r| r.processing)
            .or_else(|| runners.first())
            .map(|r| r.pid);

        Snapshot {
            t: now,
            ollama: self.ollama_url.clone(),
            link: st.link.clone(),
            models: st.models.clone(),
            gpus: st.gpus.values().cloned().collect(),
            gpu_err: st.gpu_err.clone(),
            win: st.sys.clone(),
            win_err: st.sys_err.clone(),
            runners,
            active_pid,
            sorties: st.sorties.iter().take(30).cloned().collect(),
            energy: st.energy.snapshot_at(now),
            log: if self.ollama_local {
                LogStatus {
                    ok: st.log_parser.ok,
                    err: st.log_parser.err.clone(),
                    path: self.log_path.display().to_string(),
                }
            } else {
                LogStatus::default()
            },
            hist: st.history.back().cloned(),
            engine: Some(self.engine_meta(st, now)),
        }
    }

    fn engine_meta(&self, st: &EngineState, now: i64) -> EngineMeta {
        EngineMeta {
            kind: "rust".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            replay: self.replay_mode,
            playback: st.playback.as_ref().map(|p| p.status),
            recording: st.recorder.status(now),
        }
    }

    pub fn sync_runners_from_procs(self: &Arc<Self>, procs: &[ProcessTelemetryWire]) {
        if !self.ollama_local {
            return;
        }
        let mut to_spawn: Vec<(u32, u16)> = Vec::new();
        {
            let mut st = self.inner.write().expect("state lock");
            let mut seen = std::collections::HashSet::new();
            for p in procs {
                if p.role != "runner" {
                    continue;
                }
                let Some(port) = p.port else {
                    continue;
                };
                seen.insert(p.pid);
                let replaced = |r: &RunnerTrack| {
                    r.pid != 0
                        && r.port == port
                        && (r.pid != p.pid
                            || r.started
                                .as_ref()
                                .zip(p.started.as_ref())
                                .is_some_and(|(old, new)| old != new))
                };
                if st
                    .runners
                    .get(&p.pid)
                    .is_none_or(|r| r.port != port || replaced(r))
                {
                    if st.runners.values().any(replaced) {
                        st.log_parser.forget_runner(port);
                    }
                    let mut track =
                        RunnerTrack::new(p.pid, port, p.cmd.clone().unwrap_or_default());
                    track.started.clone_from(&p.started);
                    st.runners.insert(p.pid, track);
                    to_spawn.push((p.pid, port));
                }
            }
            st.runners.retain(|pid, _| *pid == 0 || seen.contains(pid));
            // Also keep synthetic log-discovered runner (pid 0) if no OS runner exists for that port
            let log_port = st.log_parser.current_port;
            let has_os_runner_for_log_port =
                log_port.is_some_and(|lp| st.runners.values().any(|r| r.pid != 0 && r.port == lp));
            if !st.models.is_empty()
                && !has_os_runner_for_log_port
                && let Some(lp) = log_port
            {
                let need_new = st.runners.get(&0).is_none_or(|r| r.port != lp);
                if need_new {
                    let track = RunnerTrack::new(0, lp, format!("llama-server --port {lp}"));
                    st.runners.insert(0, track);
                    to_spawn.push((0, lp));
                }
            } else {
                st.runners.remove(&0);
            }
        }

        for (pid, port) in to_spawn {
            // Bind the future to this exact track before the executor can delay its first poll.
            tokio::spawn(crate::telemetry::ollama::poll_runner(
                Arc::clone(self),
                pid,
                port,
            ));
        }
    }

    pub fn record_flight(&self, rec: FlightRecord) -> std::io::Result<()> {
        let mut st = self.inner.write().expect("state lock");
        st.flight_store.record(rec)
    }

    pub fn save_recording(&self, path: &std::path::Path) -> anyhow::Result<usize> {
        let mut st = self.inner.write().expect("state lock");
        let history: Vec<_> = st.history.iter().cloned().collect();
        let frames = st
            .recorder
            .save_to_file(path, &history, st.flight_store.list())?;
        st.recorder.stop();
        Ok(frames)
    }

    pub fn listen_port(&self) -> u16 {
        self.port.load(Ordering::Relaxed)
    }
}

pub fn parse_flags(cmd: &str) -> BTreeMap<String, Value> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    for ch in cmd.chars() {
        match ch {
            '"' => in_quote = !in_quote,
            c if c.is_whitespace() && !in_quote => {
                if !cur.is_empty() {
                    tokens.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }

    let mut flags = BTreeMap::new();
    let mut i = 1;
    while i < tokens.len() {
        let t = &tokens[i];
        if !t.starts_with('-') {
            i += 1;
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            flags.insert(k.to_string(), Value::String(v.to_string()));
            i += 1;
            continue;
        }
        if i + 1 < tokens.len() && !tokens[i + 1].starts_with('-') {
            flags.insert(t.clone(), Value::String(tokens[i + 1].clone()));
            i += 2;
        } else {
            flags.insert(t.clone(), Value::Bool(true));
            i += 1;
        }
    }
    flags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_flags_with_quotes_and_equals() {
        let flags = parse_flags(
            r#"llama-server.exe --model "C:\Users\me\blob" --port=49462 --flash-attn --ctx-size 8192"#,
        );
        assert_eq!(
            flags.get("--model").and_then(|v| v.as_str()),
            Some(r"C:\Users\me\blob")
        );
        assert_eq!(flags.get("--port").and_then(|v| v.as_str()), Some("49462"));
        assert_eq!(
            flags.get("--flash-attn").and_then(|v| v.as_bool()),
            Some(true)
        );
        assert_eq!(
            flags.get("--ctx-size").and_then(|v| v.as_str()),
            Some("8192")
        );
    }

    #[test]
    fn remote_ollama_keeps_host_log_and_runner_out_of_snapshot() {
        let state = AppState::new(
            "https://ollama.example.com".to_owned(),
            PathBuf::from("host-log"),
            false,
            String::new(),
            String::new(),
            false,
            FlightStore::in_memory(),
        );
        state.sync_runners_from_procs(&[ProcessTelemetryWire {
            pid: 42,
            role: "runner".to_owned(),
            port: Some(48888),
            ..Default::default()
        }]);
        let snap = state.build_snapshot();
        assert!(snap.runners.is_empty());
        assert!(snap.log.path.is_empty());
    }

    #[tokio::test]
    async fn a_recycled_pid_and_port_do_not_keep_an_earlier_runners_load_or_tasks() {
        let state = AppState::new(
            "http://127.0.0.1:11434".into(),
            Default::default(),
            false,
            String::new(),
            String::new(),
            false,
            FlightStore::in_memory(),
        );
        let mut sample = ProcessTelemetryWire {
            pid: 41,
            role: "runner".into(),
            port: Some(6000),
            started: Some("first".into()),
            ..Default::default()
        };
        state.sync_runners_from_procs(std::slice::from_ref(&sample));
        let before = {
            let mut inner = state.inner.write().unwrap();
            inner.log_parser.ingest_chunk(
                "msg=\"starting llama-server\" args=\"--port 6000\"\n\
                spec common_specu: adding speculative implementation 'ngram-simple'\n\
                srv    load_model: speculative decoding context initialized\n",
            );
            assert!(
                inner
                    .log_parser
                    .get_load(6000)
                    .unwrap()
                    .speculative
                    .is_some()
            );
            inner.runners[&41].generation.clone()
        };
        state.sync_runners_from_procs(std::slice::from_ref(&sample));
        assert!(Arc::ptr_eq(
            &before,
            &state.inner.read().unwrap().runners[&41].generation
        ));
        sample.started = Some("second".into());
        state.sync_runners_from_procs(&[sample]);
        let inner = state.inner.read().unwrap();
        assert!(!Arc::ptr_eq(&before, &inner.runners[&41].generation));
        assert!(inner.log_parser.get_load(6000).is_none());
        assert_eq!(inner.log_parser.draft_status(6000), "unavailable");
    }

    #[test]
    fn does_not_guess_model_when_multiple_models_are_loaded() {
        let mut state = EngineState::new(FlightStore::in_memory());
        state.models = vec![
            serde_json::json!({"name": "one"}),
            serde_json::json!({"name": "two"}),
        ];
        state.push_sortie(SortieRecord::default());
        assert!(state.sorties[0].model.is_none());
    }
}
