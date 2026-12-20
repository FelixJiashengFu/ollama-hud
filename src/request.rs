//! Correlate an HTTP generation with its own evidence. Nothing here stores
//! prompts, completions, request bodies or the contents of the server log.
mod history;
pub(crate) use crate::drafts::reader::ReaderCache;
pub(crate) use history::draft_routes;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use serde::Serialize;
use serde_json::Value;

use crate::cli::{default_log_path, parse_ollama_host};
use crate::drafts::{DraftStats, DraftWindow, parse_response};
use crate::state::AppState;

#[derive(Default)]
struct Readers {
    active: usize,
    revision: u64,
}

static LOGS: LazyLock<Mutex<HashMap<PathBuf, Readers>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Even overlapping requests which are cancelled before completing must
/// invalidate attribution for other requests that shared their capture window.
struct Lease {
    path: PathBuf,
    revision: u64,
    overlapped: bool,
}

impl Lease {
    fn new(path: PathBuf) -> Self {
        let mut logs = LOGS.lock().expect("log capture lock");
        let readers = logs.entry(path.clone()).or_default();
        readers.active += 1;
        readers.revision = readers.revision.wrapping_add(1);
        Self {
            path,
            revision: readers.revision,
            overlapped: readers.active > 1,
        }
    }

    fn overlapped(&self) -> bool {
        self.overlapped
            || LOGS
                .lock()
                .expect("log capture lock")
                .get(&self.path)
                .is_none_or(|r| r.revision != self.revision)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut logs = LOGS.lock().expect("log capture lock");
        if let Some(readers) = logs.get_mut(&self.path) {
            readers.active -= 1;
            if readers.active == 0 {
                logs.remove(&self.path);
            }
        }
    }
}

fn log_for(base: &str, explicit: Option<&Path>, state: Option<&AppState>) -> Option<PathBuf> {
    let base = parse_ollama_host(base).ok()?;
    let url = reqwest::Url::parse(&base).ok()?;
    let host = url.host_str()?.trim_end_matches('.');
    if !matches!(host, "127.0.0.1" | "localhost" | "[::1]") {
        return None;
    }
    if let Some(st) = state
        && (st.replay_mode || !st.ollama_local || parse_ollama_host(&st.ollama_url).ok()? != base)
    {
        return None;
    }
    if let Some(path) = explicit {
        return Some(path.to_owned());
    }
    let default = default_log_path();
    if let Some(st) = state
        && st.log_path != default
    {
        return Some(st.log_path.clone());
    }
    (url.scheme() == "http" && url.port() == Some(11434) && url.path() == "/").then_some(default)
}

pub(crate) fn matching_log(state: &AppState) -> bool {
    log_for(&state.ollama_url, None, Some(state)).is_some()
}

#[derive(Default)]
struct Runner {
    ambiguous: bool,
    port: Option<u16>,
    implementation: Option<String>,
}

impl Runner {
    fn snapshot(state: Option<&AppState>) -> Self {
        let Some(st) = state else {
            return Self::default();
        };
        let inner = st.inner.read().expect("state lock");
        let mut ports = inner.runners.values().map(|r| r.port);
        let port = ports.next().or(inner.log_parser.current_port);
        let ambiguous = inner.models.len() > 1
            || ports.any(|p| Some(p) != port)
            || port.is_some_and(|p| inner.log_parser.draft_status(p) == "ambiguous");
        Self {
            ambiguous,
            port,
            implementation: port
                .and_then(|p| inner.log_parser.get_load(p))
                .and_then(|l| l.speculative.clone()),
        }
    }
}

#[derive(Serialize)]
pub(crate) struct RequestEvidence {
    pub(crate) request_id: String,
    pub(crate) runner_port: Option<u16>,
    pub(crate) speculative: Option<String>,
    pub(crate) drafts: DraftStats,
}

pub struct Capture {
    request_id: String,
    window: Option<(Lease, DraftWindow)>,
    before: Runner,
    state: Option<Arc<AppState>>,
}

impl Capture {
    /// Open before dispatch. Default logs are never consulted for a remote URL
    /// or an unrelated port. Dropping a capture releases its lease.
    pub fn start(base: &str, log: Option<&Path>, state: Option<Arc<AppState>>) -> Self {
        let window = log_for(base, log, state.as_deref())
            .and_then(|path| path.canonicalize().ok())
            .filter(|path| path.is_file())
            .and_then(|path| {
                let lease = Lease::new(path);
                let cache = state.as_ref().map(|st| &st.draft_reader);
                let window = DraftWindow::open_cached(&lease.path, cache).ok()?;
                Some((lease, window))
            });
        let before = if window.is_some() {
            Runner::snapshot(state.as_deref())
        } else {
            Runner::default()
        };
        Self {
            request_id: format!("{:032x}", rand::random::<u128>()),
            window,
            before,
            state,
        }
    }

    pub fn finish(self, final_chunk: &Value) -> Value {
        serde_json::to_value(self.finish_record(final_chunk)).expect("serializable draft counters")
    }

    pub(crate) fn finish_record(self, final_chunk: &Value) -> RequestEvidence {
        let mut drafts = if final_chunk.get("error").is_some_and(|v| !v.is_null())
            || final_chunk["done"] == false
        {
            DraftStats::missing("unavailable", "incomplete_response")
        } else if matches!(
            final_chunk["done_reason"].as_str(),
            Some("cancelled" | "canceled")
        ) {
            DraftStats::missing("cancelled", "cancelled_request")
        } else {
            parse_response(final_chunk).reconcile(self.observation(final_chunk))
        };
        if let Some(slot) = final_chunk["id_slot"].as_i64().filter(|&n| n >= 0)
            && drafts.status == "measured"
        {
            if drafts.slot_id.is_some_and(|id| id != slot) {
                drafts = DraftStats::missing("ambiguous", "slot_mismatch");
            } else {
                drafts.slot_id = Some(slot);
            }
        }
        RequestEvidence {
            request_id: self.request_id,
            runner_port: drafts.port,
            speculative: drafts.implementation.clone(),
            drafts,
        }
    }

    fn observation(&self, final_chunk: &Value) -> DraftStats {
        let Some((lease, window)) = &self.window else {
            return DraftStats::missing("unavailable", "no_matching_log");
        };
        if lease.overlapped() {
            return DraftStats::missing("ambiguous", "overlapping_requests");
        }
        let after = Runner::snapshot(self.state.as_deref());
        if self.before.ambiguous || after.ambiguous {
            return DraftStats::missing("ambiguous", "multiple_runners");
        }
        let mut d = window.finish(&lease.path, final_chunk["eval_count"].as_u64());
        if lease.overlapped() {
            return DraftStats::missing("ambiguous", "overlapping_requests");
        }
        if d.task_id.is_some() {
            if d.port.zip(after.port).is_some_and(|(a, b)| a != b)
                || self
                    .before
                    .port
                    .zip(after.port)
                    .is_some_and(|(a, b)| a != b)
                    && d.port.is_none()
            {
                return DraftStats::missing("ambiguous", "runner_changed");
            }
            d.port = d.port.or(after.port);
            if self.before.port == after.port {
                d.implementation = d.implementation.or(after.implementation);
            }
        }
        d
    }
}
