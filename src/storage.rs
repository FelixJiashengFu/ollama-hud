use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::models::{FlightRecord, ModelStats};

const MAX_FLIGHTS: usize = 500;
const MAX_LINE: usize = 256 * 1024;
const COMPACT_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, PartialEq)]
struct Revision {
    key: (u64, u64),
    len: u64,
    modified: Option<std::time::SystemTime>,
}

fn revision(path: &Path) -> io::Result<Option<Revision>> {
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !meta.is_file() {
        return Err(io::Error::other("Not a regular flight log"));
    }
    Ok(Some(Revision {
        key: crate::drafts::file_key(&meta),
        len: meta.len(),
        modified: meta.modified().ok(),
    }))
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn write_lease(path: &Path) -> io::Result<File> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    crate::lab::store::lease(&sibling(path, ".lock")).map_err(io::Error::other)
}

/// Persistent JSONL flight log backing cross-device history and per-model analytics.
#[derive(Debug)]
pub struct FlightStore {
    path: PathBuf,
    flights: Vec<FlightRecord>,
    revision: Option<Revision>,
    lines: usize,
    damaged: bool,
    legacy: bool,
}

impl FlightStore {
    pub fn load(path: PathBuf) -> Self {
        let mut store = Self {
            path,
            ..Self::in_memory()
        };
        if let Err(err) = store.reload() {
            tracing::warn!(path=%store.path.display(),%err,"Could not read the full flight log");
        }
        store
    }

    pub fn in_memory() -> Self {
        Self {
            path: PathBuf::new(),
            flights: Vec::new(),
            revision: None,
            lines: 0,
            damaged: false,
            legacy: false,
        }
    }

    fn reload(&mut self) -> io::Result<()> {
        let current = revision(&self.path)?;
        if current == self.revision {
            return Ok(());
        }
        let mut flights = Vec::new();
        let mut lines = 0;
        let mut damaged = false;
        let mut legacy = false;
        if current.is_some() {
            let mut reader = BufReader::new(File::open(&self.path)?);
            let mut line = Vec::new();
            loop {
                line.clear();
                let n = reader
                    .by_ref()
                    .take((MAX_LINE + 2) as u64)
                    .read_until(b'\n', &mut line)?;
                if n == 0 {
                    break;
                }
                lines += 1;
                if n > MAX_LINE + 1 && line.last() != Some(&b'\n') {
                    reader.skip_until(b'\n')?;
                    damaged = true;
                    continue;
                }
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                let Ok(mut rec) = serde_json::from_slice::<FlightRecord>(&line) else {
                    damaged = true;
                    continue;
                };
                if validate(&rec).is_err() {
                    damaged = true;
                    // Preserve usable legacy timings when just the new
                    // optional extension is damaged. Never repair the file
                    // in place or present invalid counters as observations.
                    rec.drafts = Some(crate::drafts::DraftStats::missing(
                        "invalid",
                        "invalid_saved_counters",
                    ));
                    if validate(&rec).is_err() {
                        continue;
                    }
                }
                legacy |= rec.request_id.is_none();
                if !duplicate(&flights, &rec) {
                    insert_flight(&mut flights, rec);
                }
            }
        }
        self.flights = flights;
        self.lines = lines;
        self.revision = current;
        self.damaged = damaged;
        self.legacy = legacy;
        Ok(())
    }

    pub fn list(&self) -> &[FlightRecord] {
        &self.flights
    }

    pub(crate) fn root(&self) -> Option<PathBuf> {
        self.path.parent().map(Path::to_path_buf)
    }

    pub fn record(&mut self, rec: FlightRecord) -> std::io::Result<()> {
        validate(&rec)?;
        let line = serde_json::to_vec(&rec).map_err(io::Error::other)?;
        if line.len() > MAX_LINE {
            return Err(invalid("Flight record exceeds 256 KiB"));
        }
        let guard = if self.root().is_some() {
            let lock = write_lease(&self.path)?;
            // A web and a desktop process may share the same flight log.
            self.reload()?;
            Some(lock)
        } else {
            None
        };
        if duplicate(&self.flights, &rec) {
            return Ok(());
        }
        if guard.is_some() {
            append_jsonl(&self.path, &line)?;
            self.revision = revision(&self.path).ok().flatten();
            self.lines += 1;
        }
        insert_flight(&mut self.flights, rec);
        // Keep hysteresis even when the retained traces alone exceed 8 MiB.
        // A large history must not be rewritten on every new request.
        let large = self
            .revision
            .as_ref()
            .is_some_and(|r| r.len >= COMPACT_BYTES);
        let threshold = if large {
            MAX_FLIGHTS + 64
        } else {
            MAX_FLIGHTS * 2
        };
        if self.lines >= threshold
            && let Err(err) = self.compact()
        {
            // The append succeeded. Leave it durable even if the disk is
            // full or a reader prevents replacement on Windows.
            tracing::warn!(%err,"Preserved the original flight log after failed compaction");
        }
        Ok(())
    }

    fn compact(&mut self) -> io::Result<()> {
        if self.revision.is_none()
            || self.revision != revision(&self.path)?
            || self.path.symlink_metadata()?.is_symlink()
        {
            return Err(io::Error::other("Flight log changed during compaction"));
        }
        let parent = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        // A pre-upgrade archive is immutable. If an unparseable line is
        // encountered later, preserve the whole original instead of deleting
        // data that could belong to a newer version.
        if self.legacy || self.damaged {
            let backup = sibling(&self.path, ".before-hud-0.5.bak");
            if !backup.try_exists()? {
                let mut archive = tempfile::NamedTempFile::new_in(parent)?;
                io::copy(&mut File::open(&self.path)?, &mut archive)?;
                archive.as_file().sync_all()?;
                archive.persist_noclobber(&backup).map_err(|e| e.error)?;
            } else if self.damaged {
                return Err(io::Error::other(
                    "Unrecognized flight entries require preservation",
                ));
            }
        }
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        for rec in self.flights.iter().rev() {
            serde_json::to_writer(&mut file, rec).map_err(io::Error::other)?;
            file.write_all(b"\n")?;
        }
        file.as_file().sync_all()?;
        if self.revision != revision(&self.path)? {
            return Err(io::Error::other("Concurrent flight log update"));
        }
        file.persist(&self.path).map_err(|e| e.error)?;
        self.revision = revision(&self.path)?;
        self.lines = self.flights.len();
        self.legacy = false;
        self.damaged = false;
        Ok(())
    }

    pub fn clear(&mut self) -> std::io::Result<()> {
        if !self.path.as_os_str().is_empty() {
            let _guard = write_lease(&self.path)?;
            match OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&self.path)
            {
                Ok(_) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
        }
        self.flights.clear();
        self.revision = None;
        self.lines = 0;
        self.legacy = false;
        self.damaged = false;
        Ok(())
    }

    pub fn compute_stats(&self) -> Vec<ModelStats> {
        let mut by_model: BTreeMap<String, Vec<&FlightRecord>> = BTreeMap::new();
        for f in &self.flights {
            let key = f
                .model
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "unknown".to_string());
            by_model.entry(key).or_default().push(f);
        }

        by_model
            .into_iter()
            .map(|(model, recs)| {
                let flights = recs.len();
                let mut total_prompt = 0u64;
                let mut total_decoded = 0u64;
                let mut tg_sum = 0.0;
                let mut tg_cnt = 0usize;
                let mut peak_tg: Option<f64> = None;
                let mut pp_sum = 0.0;
                let mut pp_cnt = 0usize;
                let mut ttft_sum = 0.0;
                let mut ttft_cnt = 0usize;
                let mut total_energy = 0.0;
                let mut eff_tok = 0.0;
                let mut eff_j = 0.0;
                let mut truncated_count = 0usize;

                for r in recs {
                    total_prompt = total_prompt.saturating_add(r.prompt_tokens.unwrap_or(0));
                    total_decoded = total_decoded.saturating_add(r.decoded.unwrap_or(0));
                    if let Some(tg) = r.tg_rate
                        && tg.is_finite()
                        && tg > 0.0
                    {
                        tg_sum += tg;
                        tg_cnt += 1;
                        peak_tg = Some(peak_tg.map_or(tg, |p| p.max(tg)));
                    }
                    if let Some(pp) = r.pp_rate
                        && pp.is_finite()
                        && pp > 0.0
                    {
                        pp_sum += pp;
                        pp_cnt += 1;
                    }
                    if let Some(ttft) = r.ttft
                        && ttft.is_finite()
                        && ttft >= 0.0
                    {
                        ttft_sum += ttft;
                        ttft_cnt += 1;
                    }
                    if let Some(ej) = r.energy_j
                        && ej.is_finite()
                        && ej > 0.0
                    {
                        total_energy += ej;
                        if let Some(dec) = r.decoded
                            && dec > 0
                        {
                            eff_tok += dec as f64;
                            eff_j += ej;
                        }
                    }
                    if r.truncated {
                        truncated_count += 1;
                    }
                }

                ModelStats {
                    model,
                    flights,
                    total_prompt_tokens: total_prompt,
                    total_decoded_tokens: total_decoded,
                    avg_tg_rate: average(tg_sum, tg_cnt as f64),
                    peak_tg_rate: peak_tg,
                    avg_pp_rate: average(pp_sum, pp_cnt as f64),
                    avg_ttft: average(ttft_sum, ttft_cnt as f64),
                    total_energy_j: total_energy,
                    avg_efficiency: average(eff_tok, eff_j),
                    truncated_count,
                }
            })
            .collect()
    }
}

fn average(sum: f64, weight: f64) -> Option<f64> {
    if weight > 0.0 {
        Some(sum / weight)
    } else {
        None
    }
}

fn insert_flight(flights: &mut Vec<FlightRecord>, rec: FlightRecord) {
    let position = flights.partition_point(|flight| flight.start > rec.start);
    if position < MAX_FLIGHTS {
        flights.insert(position, rec);
        flights.truncate(MAX_FLIGHTS);
    }
}

fn duplicate(flights: &[FlightRecord], rec: &FlightRecord) -> bool {
    flights
        .iter()
        .any(|f| match (&f.request_id, &rec.request_id) {
            (Some(a), Some(b)) => a == b,
            (None, None) => f.start == rec.start && f.src == rec.src && f.model == rec.model,
            _ => false,
        })
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason)
}

fn validate(rec: &FlightRecord) -> io::Result<()> {
    if rec
        .request_id
        .as_ref()
        .is_some_and(|s| s.is_empty() || s.len() > 128 || s.chars().any(char::is_whitespace))
        || rec.port == Some(0)
        || [&rec.quantization, &rec.speculative]
            .into_iter()
            .flatten()
            .any(|s| s.len() > 128 || s.chars().any(char::is_control))
        || [rec.prefill_ms, rec.decode_ms, rec.wall_ms]
            .into_iter()
            .flatten()
            .any(|v| !v.is_finite() || v < 0.)
    {
        return Err(invalid("Invalid request identity or duration"));
    }
    if let Some(d) = &rec.drafts
        && (!d.is_consistent(rec.decoded)
            || d.status == "measured"
                && matches!(
                    rec.done_reason.as_deref(),
                    Some("cancelled" | "canceled" | "error")
                )
            || rec.port.zip(d.port).is_some_and(|(a, b)| a != b)
            || rec
                .speculative
                .as_ref()
                .zip(d.implementation.as_ref())
                .is_some_and(|(a, b)| a != b))
    {
        return Err(invalid("Inconsistent or oversized draft evidence"));
    }
    Ok(())
}

fn append_jsonl(path: &Path, json: &[u8]) -> std::io::Result<()> {
    let mut f = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)?;
    let mut line = Vec::new();
    if f.metadata()?.len() > 0 {
        f.seek(SeekFrom::End(-1))?;
        let mut last = [0];
        f.read_exact(&mut last)?;
        if last[0] != b'\n' {
            line.push(b'\n');
        }
    }
    line.extend_from_slice(json);
    line.push(b'\n');
    f.write_all(&line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flight(id: &str, start: i64) -> FlightRecord {
        FlightRecord {
            request_id: Some(id.to_owned()),
            start,
            src: "test".into(),
            model: Some("test".into()),
            ..Default::default()
        }
    }

    #[test]
    fn independent_request_ids_survive_equal_timestamps_and_retries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("flights.jsonl");
        let mut a = FlightStore::load(path.clone());
        let mut b = FlightStore::load(path.clone());
        assert_eq!(a.root(), Some(dir.path().to_path_buf()));
        assert!(FlightStore::in_memory().root().is_none());
        a.record(flight("a", 1)).unwrap();
        b.record(flight("b", 1)).unwrap();
        a.record(flight("a", 2)).unwrap();
        assert_eq!(a.list().len(), 2);
        assert_eq!(b.list().len(), 2);
        let reloaded = FlightStore::load(path.clone());
        assert_eq!(reloaded.list()[0].request_id.as_deref(), Some("b"));
        assert_eq!(reloaded.list()[1].request_id.as_deref(), Some("a"));
        let _locked = write_lease(&path).unwrap();
        assert!(a.record(flight("c", 1)).is_err());
        assert!(a.clear().is_err());
        assert_eq!(a.list().len(), 2);
    }

    #[test]
    fn damaged_rows_dont_prevent_later_valid_entries_and_archive_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("flights.jsonl");
        let mut text = "x".repeat(MAX_LINE * 2);
        text.push_str("\n{\"start\":1}\n");
        fs::write(&path, &text).unwrap();
        let mut store = FlightStore::load(path.clone());
        assert_eq!(store.list().len(), 1);
        assert!(store.damaged);
        store.compact().unwrap();
        let backup = sibling(&path, ".before-hud-0.5.bak");
        assert_eq!(fs::read_to_string(&backup).unwrap(), text);
        fs::write(&path, b"damaged\n{\"start\":2}\n").unwrap();
        store.reload().unwrap();
        assert!(store.compact().is_err());
        assert_eq!(fs::read_to_string(&backup).unwrap(), text);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "damaged\n{\"start\":2}\n"
        );
    }

    #[test]
    fn full_log_compacts_to_the_newest_five_hundred_without_losing_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("flights.jsonl");
        let mut file = File::create(&path).unwrap();
        for i in (1..1000).rev() {
            writeln!(file, "{{\"start\":{i}}}").unwrap();
        }
        drop(file);
        let mut store = FlightStore::load(path.clone());
        store.record(flight("fresh", 1000)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 500);
        assert_eq!(
            fs::read_to_string(sibling(&path, ".before-hud-0.5.bak"))
                .unwrap()
                .lines()
                .count(),
            1000
        );
        let after = FlightStore::load(path);
        assert_eq!(after.list().len(), MAX_FLIGHTS);
        assert_eq!(after.list()[0].start, 1000);
        assert_eq!(after.list()[499].start, 501);
        assert_eq!(after.list()[0].request_id.as_deref(), Some("fresh"));
    }

    #[test]
    fn rejects_inconsistent_counters_and_size_without_touching_history() {
        let mut store = FlightStore::in_memory();
        let mut rec = flight("a", 1);
        rec.drafts = Some(crate::drafts::DraftStats::from_counts(12, 8, "response"));
        let mut cancelled = rec.clone();
        cancelled.done_reason = Some("cancelled".into());
        assert!(store.record(cancelled).is_err());
        let mut corrupt = rec.clone();
        corrupt.drafts.as_mut().unwrap().acceptance = Some(1.);
        assert_eq!(
            store.record(corrupt).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        let mut too_many = rec.clone();
        too_many.drafts.as_mut().unwrap().accepted_by_position = Some(vec![0; 513]);
        assert!(store.record(too_many).is_err());
        let mut big = rec.clone();
        big.src = "x".repeat(MAX_LINE);
        assert!(store.record(big).is_err());
        assert!(store.list().is_empty());
        store.record(rec).unwrap();
        assert_eq!(store.list().len(), 1);
    }

    #[test]
    fn preserved_legacy_rows_do_not_shadow_distinct_request_ids() {
        let mut store = FlightStore::in_memory();
        let mut legacy = flight("obsolete", 100);
        legacy.request_id = None;
        store.record(legacy.clone()).unwrap();
        store.record(legacy).unwrap();
        store.record(flight("fresh", 100)).unwrap();
        assert_eq!(store.list().len(), 2);
        assert_eq!(store.list()[0].request_id.as_deref(), Some("fresh"));
    }

    #[test]
    fn loading_corrupt_counters_preserves_usable_flight_timings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("flights.jsonl");
        let invalid = serde_json::json!({"start":100,"ttft":0.55,"drafts":{
            "status":"measured","accepted":9,"generated":1
        }});
        fs::write(&path, invalid.to_string()).unwrap();
        let store = FlightStore::load(path.clone());
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.list()[0].ttft, Some(0.55));
        assert_eq!(store.list()[0].drafts.as_ref().unwrap().status, "invalid");
        assert_eq!(fs::read_to_string(path).unwrap(), invalid.to_string());
    }

    #[test]
    fn persists_and_aggregates_flights() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("flights.jsonl");
        let mut store = FlightStore::load(path.clone());
        store
            .record(FlightRecord {
                start: 1000,
                end: Some(2000),
                src: "test".into(),
                model: Some("gemma4:12b".into()),
                prompt_tokens: Some(100),
                decoded: Some(200),
                ttft: Some(0.5),
                pp_rate: Some(250.0),
                tg_rate: Some(20.0),
                energy_j: Some(1000.0),
                ..Default::default()
            })
            .unwrap();
        store
            .record(FlightRecord {
                start: 3000,
                end: Some(4000),
                src: "test".into(),
                model: Some("gemma4:12b".into()),
                prompt_tokens: Some(50),
                decoded: Some(300),
                ttft: Some(0.3),
                pp_rate: Some(350.0),
                tg_rate: Some(30.0),
                energy_j: Some(1500.0),
                truncated: true,
                ..Default::default()
            })
            .unwrap();

        let reloaded = FlightStore::load(path);
        assert_eq!(reloaded.list().len(), 2);
        let stats = reloaded.compute_stats();
        assert_eq!(stats.len(), 1);
        assert_eq!(stats[0].total_decoded_tokens, 500);
        assert!((stats[0].avg_tg_rate.unwrap() - 25.0).abs() < 1e-6);
        assert!((stats[0].peak_tg_rate.unwrap() - 30.0).abs() < 1e-6);
        assert!((stats[0].avg_efficiency.unwrap() - 0.2).abs() < 1e-6);
        assert_eq!(stats[0].truncated_count, 1);
    }

    #[test]
    fn disk_errors_do_not_change_the_in_memory_log() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("flights.jsonl");
        let mut store = FlightStore::load(path.clone());
        store
            .record(FlightRecord {
                start: 1,
                ..Default::default()
            })
            .unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(
            store
                .record(FlightRecord {
                    start: 2,
                    ..Default::default()
                })
                .is_err()
        );
        assert!(store.clear().is_err());
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.list()[0].start, 1);
    }

    #[test]
    fn appends_after_a_partial_line_without_losing_the_next_flight() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("flights.jsonl");
        std::fs::write(&path, b"{\"start\":1}\n{\"start\":").unwrap();
        let mut store = FlightStore::load(path.clone());
        store
            .record(FlightRecord {
                start: 2,
                ..Default::default()
            })
            .unwrap();
        let reloaded = FlightStore::load(path);
        assert_eq!(
            reloaded
                .list()
                .iter()
                .map(|flight| flight.start)
                .collect::<Vec<_>>(),
            vec![2, 1]
        );
    }
}
