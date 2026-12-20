//! Bounded, prompt-free request attribution from a loopback server log.
use std::fs::{File, Metadata};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::counters::Statistics;
use super::reader::{Reader, ReaderCache};
use super::{DraftStats, DraftStep, MAX_INTERVAL, MAX_LINE, MAX_POSITIONS, task_line, task_report};

const MAX_STEPS: usize = 4096;
const TAIL: usize = 64 * 1024;
const ANCHOR: usize = 128;

#[derive(Debug, Clone, Default)]
struct RunnerHint {
    port: Option<u16>,
    implementation: Option<String>,
    multiple: bool,
}

impl RunnerHint {
    fn update(&mut self, text: &str) {
        static START: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"msg="starting llama-server".*--port[=\s]+([0-9]+)"#).unwrap()
        });
        static COUNT: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#"msg="loaded runners" count=([0-9]+)\b"#).unwrap());
        static IMPLEMENTATION: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"adding speculative implementation '([a-zA-Z0-9_-]{1,64})'").unwrap()
        });
        let mut pending = None;
        for line in text.lines() {
            if line.contains("starting llama-server")
                && let Some(c) = START.captures(line)
            {
                self.port = c[1].parse().ok().filter(|&p| p != 0);
                self.implementation = None;
                pending = None;
            } else if line.contains("loaded runners")
                && let Some(c) = COUNT.captures(line)
            {
                self.multiple = &c[1] != "1";
            } else if line.contains("adding speculative")
                && let Some(c) = IMPLEMENTATION.captures(line)
            {
                pending = Some(c[1].to_owned());
            } else if line.contains("speculative decoding context initialized") {
                self.implementation = pending.take();
            }
        }
    }
}

#[derive(Debug, Default)]
struct Observation {
    id: Option<i64>,
    slot: Option<i64>,
    port: Option<u16>,
    started: bool,
    finished: bool,
    decoded: Option<u64>,
    report: Option<DraftStats>,
    steps: Vec<DraftStep>,
    invalid_trace: bool,
    statistics: Option<Statistics>,
}

impl Observation {
    fn scan(text: &str) -> Result<Self, (&'static str, &'static str)> {
        Self::scan_for(text, None)
    }

    fn scan_for(
        text: &str,
        identity: Option<(i64, i64)>,
    ) -> Result<Self, (&'static str, &'static str)> {
        if text.len() > MAX_INTERVAL {
            return Err(("truncated", "interval_too_large"));
        }
        static START: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"msg="starting llama-server".*--port[=\s]+([0-9]+)"#).unwrap()
        });
        static EVAL: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^eval time\s*=\s*[0-9.]+ ms\s*/\s*([0-9]+)\s+tokens?\b").unwrap()
        });
        static RELEASE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^stop processing:\s*n_tokens\s*=\s*[0-9]+,\s*truncated\s*=\s*(?:0|1|true|false)\b").unwrap()
        });
        static STEP: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^accepted\s+([0-9]+)\s*/\s*([0-9]+)\s+draft tokens\b").unwrap()
        });
        static CANCEL: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"cancel task, id_task = ([0-9]+)\b").unwrap());
        static LOADED: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#"msg="loaded runners" count=([0-9]+)\b"#).unwrap());
        let mut obs = Self::default();
        let mut cancelled = None;
        for line in text.lines() {
            if line.len() > MAX_LINE {
                return Err(("truncated", "line_too_large"));
            }
            if line.contains("starting llama-server") {
                if identity.is_some() || obs.id.is_some() || obs.port.is_some() {
                    return Err(("ambiguous", "runner_restart"));
                }
                obs.port = START.captures(line).and_then(|c| c[1].parse().ok());
                if obs.port.is_none_or(|p| p == 0) {
                    return Err(("ambiguous", "unknown_runner"));
                }
            }
            if let Some(c) = LOADED.captures(line)
                && &c[1] != "1"
            {
                return Err(("ambiguous", "multiple_runners"));
            }
            if let Some(c) = CANCEL.captures(line) {
                let Ok(id) = c[1].parse::<i64>() else {
                    return Err(("invalid", "invalid_cancel_id"));
                };
                if identity.is_some_and(|(_, task)| task != id) {
                    // A bare cancel line doesn't tell us which slot it freed.
                    return Err(("ambiguous", "unscoped_cancellation"));
                }
                if cancelled.replace(id).is_some_and(|prior| prior != id) {
                    return Err(("ambiguous", "multiple_tasks"));
                }
                continue;
            }
            if identity.is_none() && line.contains("#calls(b,g,a)") {
                if obs.statistics.is_some() {
                    return Err(("ambiguous", "multiple_statistics_reports"));
                }
                obs.statistics = Statistics::parse(line);
            }
            let Some(task) = task_line(line) else {
                continue;
            };
            if let Some((slot, id)) = identity {
                if task.slot.is_none() {
                    return Err(("ambiguous", "unscoped_task"));
                }
                if task.slot != Some(slot) {
                    if task.id == id {
                        return Err(("ambiguous", "slot_mismatch"));
                    }
                    continue;
                }
                if task.id != id {
                    return Err(("ambiguous", "reused_slot"));
                }
            }
            if obs.id.is_some_and(|id| id != task.id)
                || obs.slot.zip(task.slot).is_some_and(|(a, b)| a != b)
            {
                return Err(("ambiguous", "multiple_tasks"));
            }
            obs.id = Some(task.id);
            obs.slot = obs.slot.or(task.slot);
            if task.message.starts_with("new prompt,") {
                if obs.started || obs.finished || obs.report.is_some() || obs.decoded.is_some() {
                    return Err(("ambiguous", "reused_task_id"));
                }
                obs.started = true;
            } else if RELEASE.is_match(task.message) {
                if obs.finished {
                    return Err(("ambiguous", "multiple_releases"));
                }
                obs.finished = true;
            } else if let Some(c) = EVAL.captures(task.message) {
                if obs.decoded.is_some() {
                    return Err(("ambiguous", "multiple_evaluations"));
                }
                obs.decoded = c[1].parse().ok();
            } else if let Some(report) = task_report(&task) {
                if obs.report.replace(report).is_some() {
                    return Err(("ambiguous", "multiple_task_reports"));
                }
            } else if let Some(c) = STEP.captures(task.message) {
                // Replayed speculative checkpoints may emit multiple lines for
                // one step, so never build a histogram from a partial trace.
                if let (Ok(accepted), Ok(generated)) = (c[1].parse(), c[2].parse())
                    && generated > 0
                    && generated <= MAX_POSITIONS as u64
                    && accepted <= generated
                    && obs.steps.len() < MAX_STEPS
                    && !task.message.contains("checkpoint")
                {
                    obs.steps.push(DraftStep {
                        accepted,
                        generated,
                    });
                } else {
                    obs.invalid_trace = true;
                }
            }
        }
        if let Some(id) = cancelled {
            if obs.id.is_some_and(|task| task != id) {
                return Err(("ambiguous", "multiple_tasks"));
            }
            return Err(("cancelled", "cancelled_task"));
        }
        Ok(obs)
    }

    fn result(self) -> DraftStats {
        let mut stats = self
            .report
            .unwrap_or_else(|| DraftStats::missing("unavailable", "no_task_report"));
        stats.port = self.port;
        stats.task_id = self.id;
        stats.slot_id = self.slot;
        if self.invalid_trace
            || self.steps.is_empty()
            || stats.generated != Some(self.steps.iter().map(|s| s.generated).sum())
            || stats.accepted != Some(self.steps.iter().map(|s| s.accepted).sum())
        {
            return stats;
        }
        let mut positions = vec![0; self.steps.iter().map(|s| s.generated).max().unwrap() as usize];
        for step in &self.steps {
            for pos in &mut positions[..step.accepted as usize] {
                *pos += 1;
            }
        }
        stats.set_verification_steps(self.steps.len() as u64);
        stats.set_positions(positions);
        stats.steps = Some(self.steps);
        stats
    }
}

/// Single-execution log *interval* from a known private backend. Do not pass
/// a whole lifetime log. Reports for different tasks are never summed.
pub fn parse_exclusive(log: &str) -> DraftStats {
    match Observation::scan(log) {
        Ok(obs) => obs.result(),
        Err((status, reason)) => DraftStats::missing(status, reason),
    }
}

/// Use only for a native completion with a real final id_slot, unique among
/// all the HTTP responses in this batch. The caller looks up its id_task in
/// the same idle slot after completion. Never use batch position as a slot
/// ID. No unscoped lifetime or process counters are consulted.
pub fn parse_slot_interval(
    log: &str,
    slot_id: i64,
    task_id: i64,
    expected_output: u64,
) -> DraftStats {
    if slot_id < 0 || task_id < 0 || expected_output == 0 {
        return DraftStats::missing("unavailable", "missing_slot_identity");
    }
    if log.contains("loading model '") {
        return DraftStats::missing("ambiguous", "runner_restart");
    }
    match Observation::scan_for(log, Some((slot_id, task_id))) {
        Err((status, reason)) => DraftStats::missing(status, reason),
        Ok(obs) if !obs.started || !obs.finished || obs.decoded.is_none() => {
            DraftStats::missing("unavailable", "incomplete_lifecycle")
        }
        Ok(obs) if obs.decoded != Some(expected_output) => {
            DraftStats::missing("ambiguous", "output_count_mismatch")
        }
        Ok(obs) => obs.result(),
    }
}

#[cfg(unix)]
pub(crate) fn file_key(meta: &Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

#[cfg(not(unix))]
pub(crate) fn file_key(meta: &Metadata) -> (u64, u64) {
    meta.created()
        .ok()
        .and_then(|created| created.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| (d.as_secs(), u64::from(d.subsec_nanos())))
        .unwrap_or_default()
}

/// A cursor, not a copy of the log. The transient tail buffer is discarded
/// before generation. HTTP correlation remains conditional on runner isolation.
pub struct DraftWindow {
    offset: u64,
    key: (u64, u64),
    anchor: Vec<u8>,
    previous: Option<Statistics>,
    runner: RunnerHint,
    reader: Reader,
}

enum Interval {
    Rotated,
    TooLarge,
    Bytes(Vec<u8>),
}

impl DraftWindow {
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::open_cached(path, None)
    }

    pub(crate) fn open_cached(path: &Path, cache: Option<&ReaderCache>) -> io::Result<Self> {
        let reader = Reader::acquire(path, cache)?;
        let (metadata, buf) = reader.read(path, |f| {
            let metadata = f.metadata()?;
            let offset = metadata.len();
            let count = offset.min(TAIL as u64) as usize;
            f.seek(SeekFrom::Start(offset - count as u64))?;
            let mut buf = vec![0; count];
            f.read_exact(&mut buf)?;
            Ok((metadata, buf))
        })?;
        let offset = metadata.len();
        let count = buf.len();
        // A bounded suffix can start in the middle of a user-supplied
        // string. Never interpret such a fragment as a runner event.
        let first = if offset > count as u64 {
            buf.iter()
                .position(|b| *b == b'\n')
                .map_or(count, |p| p + 1)
        } else {
            0
        };
        let text = String::from_utf8_lossy(&buf[first..]);
        let previous = Statistics::last(&text);
        let mut runner = RunnerHint::default();
        runner.update(&text);
        Ok(Self {
            offset,
            key: file_key(&metadata),
            anchor: buf[count.saturating_sub(ANCHOR)..].to_vec(),
            previous,
            runner,
            reader,
        })
    }

    /// The caller must reject known overlap/multiple runners separately.
    /// Require a complete request boundary and exact output-token match.
    pub fn finish(&self, path: &Path, expected_output: Option<u64>) -> DraftStats {
        self.read(path, expected_output)
            .unwrap_or_else(|_| DraftStats::missing("unavailable", "log_unreadable"))
    }

    fn interval(&self, file: &mut File) -> io::Result<Interval> {
        let metadata = file.metadata()?;
        if self.key != file_key(&metadata) || metadata.len() < self.offset {
            return Ok(Interval::Rotated);
        }
        let len = metadata.len() - self.offset;
        if len > MAX_INTERVAL as u64 {
            return Ok(Interval::TooLarge);
        }
        file.seek(SeekFrom::Start(self.offset - self.anchor.len() as u64))?;
        let mut bytes = vec![0; self.anchor.len() + len as usize];
        file.read_exact(&mut bytes)?;
        Ok(Interval::Bytes(bytes))
    }

    fn read(&self, path: &Path, expected_output: Option<u64>) -> io::Result<DraftStats> {
        if !self.reader.current(path)? {
            return Ok(DraftStats::missing("ambiguous", "rotated_log"));
        }
        let captured = self.reader.read(path, |file| self.interval(file))?;
        if !self.reader.current(path)? {
            return Ok(DraftStats::missing("ambiguous", "rotated_log"));
        }
        let bytes = match captured {
            Interval::Bytes(bytes) => bytes,
            Interval::Rotated => return Ok(DraftStats::missing("ambiguous", "rotated_log")),
            Interval::TooLarge => {
                return Ok(DraftStats::missing("truncated", "interval_too_large"));
            }
        };
        let (anchor, bytes) = bytes.split_at(self.anchor.len());
        if anchor != self.anchor || anchor.last().is_some_and(|ch| *ch != b'\n') {
            return Ok(DraftStats::missing("ambiguous", "rotated_or_partial_log"));
        }
        if bytes.last().is_some_and(|ch| *ch != b'\n') {
            return Ok(DraftStats::missing("truncated", "incomplete_log"));
        }
        let text = String::from_utf8_lossy(bytes);
        let mut runner = self.runner.clone();
        runner.update(&text);
        if self.runner.multiple || runner.multiple {
            return Ok(DraftStats::missing("ambiguous", "multiple_runners"));
        }
        let mut obs = match Observation::scan(&text) {
            Ok(obs) => obs,
            Err((status, reason)) => return Ok(DraftStats::missing(status, reason)),
        };
        if !obs.started || !obs.finished || obs.decoded.is_none() || expected_output.is_none() {
            return Ok(DraftStats::missing("unavailable", "incomplete_lifecycle"));
        }
        if obs.decoded != expected_output {
            return Ok(DraftStats::missing("ambiguous", "output_count_mismatch"));
        }
        let delta = if obs.port.is_none() {
            self.previous
                .as_ref()
                .zip(obs.statistics.take())
                .map(|(a, b)| a.delta(&b))
        } else {
            None
        };
        let mut stats = obs.result();
        if let Some(delta) = delta {
            stats = stats.reconcile(delta);
        }
        if matches!(stats.status.as_str(), "measured" | "unavailable") {
            stats.port = stats.port.or(runner.port);
            stats.implementation = stats.implementation.or(runner.implementation);
        }
        if stats.status == "measured" {
            stats.confidence = "correlated".into();
        }
        Ok(stats)
    }
}
