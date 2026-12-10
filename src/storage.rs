use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::models::{FlightRecord, ModelStats};

const MAX_FLIGHTS: usize = 500;

/// Persistent JSONL flight log backing cross-device history and per-model analytics.
#[derive(Debug)]
pub struct FlightStore {
    path: PathBuf,
    flights: Vec<FlightRecord>,
}

impl FlightStore {
    pub fn load(path: PathBuf) -> Self {
        let mut flights = Vec::new();
        match File::open(&path) {
            Ok(file) => {
                let reader = BufReader::new(file);
                for line in reader.lines() {
                    let line = match line {
                        Ok(line) => line,
                        Err(err) if err.kind() == std::io::ErrorKind::InvalidData => continue,
                        Err(err) => {
                            tracing::warn!(path = %path.display(), %err, "could not read the rest of the flight log");
                            break;
                        }
                    };
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Ok(rec) = serde_json::from_str::<FlightRecord>(trimmed) {
                        insert_flight(&mut flights, rec);
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                tracing::warn!(path = %path.display(), %err, "could not open the flight log")
            }
        }
        Self { path, flights }
    }

    pub fn in_memory() -> Self {
        Self {
            path: PathBuf::new(),
            flights: Vec::new(),
        }
    }

    pub fn list(&self) -> &[FlightRecord] {
        &self.flights
    }

    pub fn record(&mut self, rec: FlightRecord) -> std::io::Result<()> {
        let dup = self
            .flights
            .iter()
            .any(|f| f.start == rec.start && f.src == rec.src && f.model == rec.model);
        if dup {
            return Ok(());
        }
        if !self.path.as_os_str().is_empty() {
            append_jsonl(&self.path, &rec)?;
        }
        insert_flight(&mut self.flights, rec);
        Ok(())
    }

    pub fn clear(&mut self) -> std::io::Result<()> {
        if !self.path.as_os_str().is_empty() {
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
                    avg_tg_rate: (tg_cnt > 0).then(|| tg_sum / tg_cnt as f64),
                    peak_tg_rate: peak_tg,
                    avg_pp_rate: (pp_cnt > 0).then(|| pp_sum / pp_cnt as f64),
                    avg_ttft: (ttft_cnt > 0).then(|| ttft_sum / ttft_cnt as f64),
                    total_energy_j: total_energy,
                    avg_efficiency: (eff_j > 0.0).then(|| eff_tok / eff_j),
                    truncated_count,
                }
            })
            .collect()
    }
}

fn insert_flight(flights: &mut Vec<FlightRecord>, rec: FlightRecord) {
    let position = flights.partition_point(|flight| flight.start > rec.start);
    if position < MAX_FLIGHTS {
        flights.insert(position, rec);
        flights.truncate(MAX_FLIGHTS);
    }
}

fn append_jsonl(path: &Path, rec: &FlightRecord) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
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
    serde_json::to_writer(&mut line, rec).map_err(std::io::Error::other)?;
    line.push(b'\n');
    f.write_all(&line)
}

#[cfg(test)]
mod tests {
    use super::*;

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
