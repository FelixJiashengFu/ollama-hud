use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::LazyLock;

use chrono::DateTime;
use regex::Regex;

use crate::models::{KvCacheInfo, LoadInfo, TaskInfo};

struct Patterns {
    start: Regex,
    time: Regex,
    sysmem: Regex,
    gpumem: Regex,
    backend: Regex,
    backend_cuda: Regex,
    backend_rocm: Regex,
    backend_metal: Regex,
    backend_vulkan: Regex,
    backend_cpu: Regex,
    device: Regex,
    metal_device: Regex,
    threads: Regex,
    offload: Regex,
    model_buf: Regex,
    kv_kind: Regex,
    kv_buf: Regex,
    kv_size: Regex,
    compute: Regex,
    flash: Regex,
    flash_on: Regex,
    speculative: Regex,
    draft_acceptance: Regex,
    mmproj: Regex,
    started: Regex,
    new_prompt: Regex,
    cached: Regex,
    reprocess: Regex,
    pp_time: Regex,
    tg_time: Regex,
    total: Regex,
    release: Regex,
    cancel: Regex,
}

static RX: LazyLock<Patterns> = LazyLock::new(|| {
    Patterns {
    start: Regex::new(r#"msg="starting llama-server".*--port[=\s]+(\d+)"#).unwrap(),
    time: Regex::new(r"^time=(\S+)").unwrap(),
    sysmem: Regex::new(r#"msg="system memory" total="([^"]+)" free="([^"]+)" free_swap="([^"]+)""#)
        .unwrap(),
    gpumem: Regex::new(r#"msg="gpu memory".*available="([^"]+)""#).unwrap(),
    backend: Regex::new(r"load_backend: loaded (\S+) backend from (.+)$").unwrap(),
    backend_cuda: Regex::new(r"(?i)cuda_v(\d+)").unwrap(),
    backend_rocm: Regex::new(r"(?i)rocm_v([\d.]+)").unwrap(),
    backend_metal: Regex::new(r"(?i)metal").unwrap(),
    backend_vulkan: Regex::new(r"(?i)vulkan").unwrap(),
    backend_cpu: Regex::new(r"(?i)ggml-cpu-(\w+)\.(?:dll|so|dylib)").unwrap(),
    device: Regex::new(r"Device \d+: (.+?), compute capability ([\d.]+)").unwrap(),
    metal_device: Regex::new(r"ggml_metal_device_init: GPU name:\s+(.+)$").unwrap(),
    threads: Regex::new(r"n_threads = (\d+) \(n_threads_batch = (\d+)\) / (\d+)").unwrap(),
    offload: Regex::new(r"offloaded (\d+)/(\d+) layers to GPU").unwrap(),
    model_buf: Regex::new(r"load_tensors:\s+(\S+) model buffer size =\s+([\d.]+) MiB").unwrap(),
    kv_kind: Regex::new(r"creating\s+(non-SWA|SWA) KV cache").unwrap(),
    kv_buf: Regex::new(r"llama_kv_cache:\s+(\S+) KV buffer size =\s+([\d.]+) MiB").unwrap(),
    kv_size: Regex::new(
        r"llama_kv_cache: size =\s+([\d.]+) MiB \(\s*(\d+) cells,\s+(\d+) layers.*K \((\w+)\).*V \((\w+)\)",
    )
    .unwrap(),
    compute: Regex::new(r"sched_reserve:\s+(\S+) compute buffer size =\s+([\d.]+) MiB").unwrap(),
    flash: Regex::new(r"llama_context: flash_attn\s+=\s+(\w+)").unwrap(),
    flash_on: Regex::new(r"flash attention is enabled").unwrap(),
    speculative: Regex::new(r"adding speculative implementation '([a-zA-Z0-9_-]{1,64})'").unwrap(),
    draft_acceptance: Regex::new(
        r"task \d+ \|\s+draft acceptance =\s+[\d.]+ \(\s*(\d+) accepted /\s*(\d+) generated\)",
    )
    .unwrap(),
    mmproj: Regex::new(r"memory usage of mmproj is ([\d.]+) MiB").unwrap(),
    started: Regex::new(r"llama-server started in ([\d.]+) seconds").unwrap(),
    new_prompt: Regex::new(r"task (\d+) \| new prompt, .*task\.n_tokens = (\d+)").unwrap(),
    cached: Regex::new(r"task (\d+) \| cached n_tokens = (\d+)").unwrap(),
    reprocess: Regex::new(r"task (\d+) \| forcing full prompt re-processing").unwrap(),
    pp_time: Regex::new(r"task (\d+) \| prompt eval time =\s+([\d.]+) ms /\s+(\d+) tokens").unwrap(),
    tg_time: Regex::new(r"task (\d+) \|\s+eval time =\s+([\d.]+) ms /\s+(\d+) tokens").unwrap(),
    total: Regex::new(r"task (\d+) \|\s+total time =\s+([\d.]+) ms").unwrap(),
    release: Regex::new(r"task (\d+) \| stop processing: n_tokens = (\d+), truncated = (\d)")
        .unwrap(),
    cancel: Regex::new(r"cancel task, id_task = (\d+)").unwrap(),
}
});

const MAX_TASKS: usize = 500;
const MAX_LOADS: usize = 128;
const MAX_READ_CHUNK: usize = 1024 * 1024;
const MAX_LINE_BYTES: usize = 64 * 1024;
const ANCHOR_BYTES: usize = 64;

#[derive(Debug, Default)]
pub struct LogParser {
    pub offset: u64,
    rest: Vec<u8>,
    anchor: Vec<u8>,
    discarding_line: bool,
    pub ok: bool,
    pub err: Option<String>,
    pub current_port: Option<u16>,
    observed_ports: Vec<u16>,
    kv_kind: String,
    pending_speculative: Option<String>,
    pub loads: HashMap<u16, LoadInfo>,
    pub tasks: HashMap<String, TaskInfo>,
    task_order: VecDeque<String>,
}

impl LogParser {
    pub(crate) fn set_observed_ports(&mut self, ports: impl Iterator<Item = u16>) {
        self.observed_ports.clear();
        self.observed_ports.extend(ports);
        self.observed_ports.sort_unstable();
        self.observed_ports.dedup();
    }

    pub fn poll_file(&mut self, path: &Path) {
        match self.read_file(path) {
            Ok(()) => {
                self.ok = true;
                self.err = None;
            }
            Err(e) => {
                self.ok = false;
                self.err = Some(e.to_string());
            }
        }
    }

    fn read_file(&mut self, path: &Path) -> std::io::Result<()> {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        let mut replaced = len < self.offset;
        if !replaced && !self.anchor.is_empty() {
            // An anchor detects rotation and copy-truncate even if the new log has already
            // grown past the previous offset, and works on all three supported platforms.
            file.seek(SeekFrom::Start(self.offset - self.anchor.len() as u64))?;
            let mut anchor = [0; ANCHOR_BYTES];
            let check = &mut anchor[..self.anchor.len()];
            match file.read_exact(check) {
                Ok(()) => replaced = check != self.anchor,
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => replaced = true,
                Err(e) => return Err(e),
            }
        }
        if replaced {
            *self = Self {
                observed_ports: std::mem::take(&mut self.observed_ports),
                ..Self::default()
            };
        }

        let to_read = len.saturating_sub(self.offset).min(MAX_READ_CHUNK as u64);
        if to_read > 0 || replaced {
            file.seek(SeekFrom::Start(self.offset))?;
            let mut chunk = Vec::with_capacity(to_read as usize);
            file.take(to_read).read_to_end(&mut chunk)?;
            if chunk.len() >= ANCHOR_BYTES {
                self.anchor.clear();
                self.anchor
                    .extend_from_slice(&chunk[chunk.len() - ANCHOR_BYTES..]);
            } else {
                let extra = (self.anchor.len() + chunk.len()).saturating_sub(ANCHOR_BYTES);
                self.anchor.drain(..extra);
                self.anchor.extend_from_slice(&chunk);
            }
            self.offset += chunk.len() as u64;
            self.ingest_bytes(&chunk);
        }
        Ok(())
    }

    pub fn ingest_chunk(&mut self, chunk: &str) {
        self.ingest_bytes(chunk.as_bytes());
    }

    fn ingest_bytes(&mut self, chunk: &[u8]) {
        for part in chunk.split_inclusive(|&byte| byte == b'\n') {
            let complete = part.ends_with(b"\n");
            if !self.discarding_line {
                let content = part.strip_suffix(b"\n").unwrap_or(part);
                if self.rest.len() + content.len() > MAX_LINE_BYTES {
                    self.discarding_line = true;
                    self.rest.clear();
                } else {
                    self.rest.extend_from_slice(content);
                }
            }
            if complete {
                if !self.discarding_line {
                    let line = std::mem::take(&mut self.rest);
                    self.parse_line(String::from_utf8_lossy(&line).trim_end_matches('\r'));
                    self.rest = line;
                    self.rest.clear();
                }
                self.discarding_line = false;
            }
        }
    }

    fn task_mut(&mut self, id: i64) -> &mut TaskInfo {
        let port = self.current_port.unwrap_or(0);
        let key = format!("{port}:{id}");
        if !self.tasks.contains_key(&key) {
            self.tasks.insert(
                key.clone(),
                TaskInfo {
                    id,
                    port,
                    ..Default::default()
                },
            );
            self.task_order.push_back(key.clone());
            while self.task_order.len() > MAX_TASKS {
                if let Some(old) = self.task_order.pop_front() {
                    self.tasks.remove(&old);
                }
            }
        }
        self.tasks.get_mut(&key).unwrap()
    }

    pub fn parse_line(&mut self, line: &str) {
        if let Some(c) = RX.start.captures(line) {
            let Ok(port @ 1..=u16::MAX) = c[1].parse::<u16>() else {
                return;
            };
            let started_at = RX
                .time
                .captures(line)
                .and_then(|tm| DateTime::parse_from_rfc3339(&tm[1]).ok())
                .map(|dt| dt.timestamp_millis());
            let info = LoadInfo {
                port,
                started_at,
                ..Default::default()
            };
            if self.loads.contains_key(&port) {
                self.tasks.retain(|_, task| task.port != port);
                self.task_order.retain(|key| self.tasks.contains_key(key));
            } else if self.loads.len() >= MAX_LOADS
                && let Some((&oldest, _)) =
                    self.loads.iter().min_by_key(|(_, info)| info.started_at)
            {
                self.loads.remove(&oldest);
            }
            self.loads.insert(port, info);
            self.current_port = Some(port);
            self.kv_kind.clear();
            self.pending_speculative = None;
            return;
        }

        let Some(port) = self.current_port else {
            return;
        };

        // Bare llama.cpp messages don't identify their runner. With multiple local runners,
        // or when the last startup doesn't match the lone running process, skip attribution.
        if !self.observed_ports.is_empty() && self.observed_ports != [port] {
            return;
        }

        if let Some(c) = RX.new_prompt.captures(line) {
            if let (Ok(id), Ok(tok)) = (c[1].parse(), c[2].parse()) {
                self.task_mut(id).prompt_tokens = Some(tok);
            }
            return;
        }
        if let Some(c) = RX.cached.captures(line) {
            if let (Ok(id), Ok(tok)) = (c[1].parse(), c[2].parse()) {
                self.task_mut(id).cached = Some(tok);
            }
            return;
        }
        if let Some(c) = RX.reprocess.captures(line) {
            if let Ok(id) = c[1].parse() {
                self.task_mut(id).reprocess = Some(true);
            }
            return;
        }
        if let Some(c) = RX.pp_time.captures(line) {
            if let (Ok(id), Ok(ms), Ok(tok)) = (c[1].parse(), c[2].parse(), c[3].parse()) {
                let t = self.task_mut(id);
                t.pp_ms = Some(ms);
                t.pp_tokens = Some(tok);
            }
            return;
        }
        if let Some(c) = RX.tg_time.captures(line) {
            if let (Ok(id), Ok(ms), Ok(tok)) = (c[1].parse(), c[2].parse(), c[3].parse()) {
                let t = self.task_mut(id);
                t.tg_ms = Some(ms);
                t.tg_tokens = Some(tok);
            }
            return;
        }
        if let Some(c) = RX.total.captures(line) {
            if let (Ok(id), Ok(ms)) = (c[1].parse(), c[2].parse()) {
                self.task_mut(id).total_ms = Some(ms);
            }
            return;
        }
        if let Some(c) = RX.release.captures(line) {
            if let (Ok(id), Ok(tok)) = (c[1].parse(), c[2].parse()) {
                let t = self.task_mut(id);
                t.final_tokens = Some(tok);
                t.truncated = Some(&c[3] == "1");
            }
            return;
        }
        if let Some(c) = RX.cancel.captures(line) {
            if let Ok(id) = c[1].parse() {
                self.task_mut(id).cancelled = Some(true);
            }
            return;
        }

        let Some(load) = self.loads.get_mut(&port) else {
            return;
        };

        if let Some(c) = RX.sysmem.captures(line)
            && load.sys_free.is_none()
        {
            load.sys_total = Some(c[1].to_string());
            load.sys_free = Some(c[2].to_string());
            load.swap_free = Some(c[3].to_string());
            return;
        }
        if let Some(c) = RX.gpumem.captures(line)
            && load.gpu_avail.is_none()
        {
            load.gpu_avail = Some(c[1].to_string());
            return;
        }
        if let Some(c) = RX.backend.captures(line) {
            let kind = &c[1];
            let path = &c[2];
            let label = if let Some(m) = RX.backend_cuda.captures(path) {
                format!("CUDA {}", &m[1])
            } else if let Some(m) = RX.backend_rocm.captures(path) {
                format!("ROCm {}", &m[1])
            } else if RX.backend_metal.is_match(path) || kind.eq_ignore_ascii_case("metal") {
                "Metal".to_string()
            } else if RX.backend_vulkan.is_match(path) || kind.eq_ignore_ascii_case("vulkan") {
                "Vulkan".to_string()
            } else if let Some(m) = RX.backend_cpu.captures(path) {
                format!("CPU {}", &m[1])
            } else {
                kind.to_string()
            };
            if !load.backends.contains(&label) {
                load.backends.push(label);
            }
            return;
        }
        if let Some(c) = RX.device.captures(line)
            && load.device.is_none()
        {
            load.device = Some(format!("{} (CUDA SM {})", &c[1], &c[2]));
            return;
        }
        if let Some(c) = RX.metal_device.captures(line)
            && load.device.is_none()
        {
            load.device = Some(format!("{} (Metal)", c[1].trim()));
            return;
        }
        if let Some(c) = RX.threads.captures(line) {
            load.threads = c[1].parse().ok();
            load.threads_batch = c[2].parse().ok();
            load.threads_max = c[3].parse().ok();
            return;
        }
        if let Some(c) = RX.offload.captures(line) {
            load.layers_gpu = c[1].parse().ok();
            load.layers_total = c[2].parse().ok();
            return;
        }
        if let Some(c) = RX.model_buf.captures(line) {
            add_mib(&mut load.model, &c[1], &c[2]);
            return;
        }
        if let Some(c) = RX.kv_kind.captures(line) {
            self.kv_kind = c[1].to_string();
            return;
        }
        if let Some(c) = RX.kv_buf.captures(line) {
            add_mib(&mut load.kv, &c[1], &c[2]);
            return;
        }
        if let Some(c) = RX.kv_size.captures(line) {
            if let (Ok(mib), Ok(cells), Ok(layers)) = (c[1].parse(), c[2].parse(), c[3].parse()) {
                load.kv_caches.push(KvCacheInfo {
                    kind: if self.kv_kind.is_empty() {
                        "KV".to_string()
                    } else {
                        self.kv_kind.clone()
                    },
                    mib,
                    cells,
                    layers,
                    type_k: c[4].to_string(),
                    type_v: c[5].to_string(),
                });
            }
            return;
        }
        if let Some(c) = RX.compute.captures(line) {
            add_mib(&mut load.compute, &c[1], &c[2]);
            return;
        }
        if let Some(c) = RX.flash.captures(line) {
            if load.flash_attn.as_deref() != Some("enabled") {
                load.flash_attn = Some(c[1].to_string());
            }
            return;
        }
        if RX.flash_on.is_match(line) {
            load.flash_attn = Some("enabled".to_string());
            return;
        }
        if let Some(c) = RX.speculative.captures(line) {
            self.pending_speculative = Some(c[1].to_string());
            return;
        }
        if line.contains("speculative decoding context initialized") {
            if let Some(name) = self.pending_speculative.take() {
                load.speculative = Some(name);
            }
            return;
        }
        if let Some(c) = RX.draft_acceptance.captures(line) {
            if let (Ok(accepted), Ok(generated)) = (c[1].parse(), c[2].parse())
                && accepted <= generated
            {
                load.draft_accepted = Some(accepted);
                load.draft_generated = Some(generated);
            }
            return;
        }
        if let Some(c) = RX.mmproj.captures(line) {
            load.mmproj_mib = c[1].parse().ok();
            return;
        }
        if let Some(c) = RX.started.captures(line)
            && load.load_seconds.is_none()
        {
            load.load_seconds = c[1].parse().ok();
        }
    }

    pub fn get_load(&self, port: u16) -> Option<&LoadInfo> {
        self.loads.get(&port)
    }

    pub fn get_load_mut(&mut self, port: u16) -> Option<&mut LoadInfo> {
        self.loads.get_mut(&port)
    }

    pub fn get_task(&self, port: u16, task_id: i64) -> Option<&TaskInfo> {
        self.tasks.get(&format!("{port}:{task_id}"))
    }
}

fn add_mib(rec: &mut BTreeMap<String, f64>, dev: &str, mib: &str) {
    if let Ok(v) = mib.parse::<f64>() {
        *rec.entry(dev.to_string()).or_insert(0.0) += v;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn parses_full_load_and_task_lifecycle() {
        let mut p = LogParser::default();
        let sample = r#"
time=2026-10-22T01:23:00.123Z level=INFO msg="starting llama-server" args="--port 49462 --model /blobs/sha"
msg="system memory" total="16.0 GiB" free="9.4 GiB" free_swap="12.0 GiB"
msg="gpu memory" available="7.2 GiB"
load_backend: loaded CUDA backend from C:\Users\x\cuda_v12\ggml-cuda.dll
load_backend: loaded CPU backend from C:\Users\x\ggml-cpu-skylakex.dll
Device 0: NVIDIA GeForce RTX 2080, compute capability 7.5
n_threads = 16 (n_threads_batch = 16) / 32
offloaded 38/49 layers to GPU
load_tensors: CUDA0 model buffer size =  6120.50 MiB
load_tensors: CPU_Mapped model buffer size =  1980.25 MiB
creating SWA KV cache
llama_kv_cache: CUDA0 KV buffer size =   128.00 MiB
llama_kv_cache: size =   128.00 MiB (  1024 cells,  30 layers,  1/1 seqs), K (f16): 64 MiB, V (f16): 64 MiB
sched_reserve: CUDA0 compute buffer size =   256.00 MiB
llama_context: flash_attn = auto
flash attention is enabled
memory usage of mmproj is 412.5 MiB
llama-server started in 12.34 seconds
task 7 | new prompt, n_ctx_slot = 4096, task.n_tokens = 128
task 7 | cached n_tokens = 16
task 7 | prompt eval time =   224.00 ms /   112 tokens ( 2.00 ms per token, 500.00 tokens per second)
task 7 |        eval time =  5000.00 ms /   100 tokens ( 50.00 ms per token, 20.00 tokens per second)
task 7 |       total time =  5224.00 ms /   212 tokens
task 7 | stop processing: n_tokens = 228, truncated = 1
"#;
        p.ingest_chunk(sample);
        let load = p.get_load(49462).expect("load parsed");
        assert_eq!(load.layers_gpu, Some(38));
        assert_eq!(load.layers_total, Some(49));
        assert_eq!(
            load.device.as_deref(),
            Some("NVIDIA GeForce RTX 2080 (CUDA SM 7.5)")
        );
        assert_eq!(load.backends, vec!["CUDA 12", "CPU skylakex"]);
        assert_eq!(load.flash_attn.as_deref(), Some("enabled"));
        assert_eq!(load.load_seconds, Some(12.34));
        assert_eq!(load.kv_caches.len(), 1);
        assert_eq!(load.kv_caches[0].kind, "SWA");
        assert_eq!(load.kv_caches[0].type_k, "f16");
        assert_eq!(load.mmproj_mib, Some(412.5));

        let task = p.get_task(49462, 7).expect("task parsed");
        assert_eq!(task.prompt_tokens, Some(128));
        assert_eq!(task.cached, Some(16));
        assert_eq!(task.pp_ms, Some(224.0));
        assert_eq!(task.tg_tokens, Some(100));
        assert_eq!(task.truncated, Some(true));
    }

    #[test]
    fn reports_initialized_speculation_and_last_reported_task_only() {
        let mut p = LogParser::default();
        let start = "msg=\"starting llama-server\" args=\"--port 55394\"\n";
        p.ingest_chunk(start);
        p.ingest_chunk("spec common_specu: adding speculative implementation 'ngram-simple'\n");
        assert!(p.get_load(55394).unwrap().speculative.is_none());
        p.ingest_chunk(
            "srv    load_model: speculative decoding context initialized\n\
             slot print_timing: id  0 | task 0 | draft acceptance = 1.00000 (  113 accepted /   113 generated), mean len = 38.67\n",
        );
        let load = p.get_load(55394).unwrap();
        assert_eq!(load.speculative.as_deref(), Some("ngram-simple"));
        assert_eq!(load.draft_accepted, Some(113));
        assert_eq!(load.draft_generated, Some(113));

        p.ingest_chunk(
            "slot print_timing: id  0 | task 32 | draft acceptance = 0.08696 (    2 accepted /    23 generated), mean len =  3.00\n\
             slot print_timing: id  0 | task 52 | total time = 180.00 ms / 24 tokens\n",
        );
        let wire = serde_json::to_value(p.get_load(55394)).unwrap();
        assert_eq!(wire["speculative"], "ngram-simple");
        assert_eq!(wire["draftAccepted"], 2);
        assert_eq!(wire["draftGenerated"], 23);

        p.ingest_chunk(start);
        let legacy = serde_json::to_value(p.get_load(55394)).unwrap();
        for key in ["speculative", "draftAccepted", "draftGenerated"] {
            assert!(legacy.get(key).is_none());
        }
        serde_json::from_value::<LoadInfo>(legacy).unwrap();
    }

    #[test]
    fn avoids_attributing_unconfirmed_or_ambiguous_speculation() {
        let mut p = LogParser::default();
        p.ingest_chunk(
            "msg=\"starting llama-server\" args=\"--port 6000\"\n\
             spec common_specu: adding speculative implementation 'ngram-simple'\n\
             msg=\"starting llama-server\" args=\"--port 6001\"\n\
             srv    load_model: speculative decoding context initialized\n\
             task 0 | draft acceptance = 0.50000 ( 3 accepted / 2 generated)\n",
        );
        p.set_observed_ports([6000, 6001].into_iter());
        p.ingest_chunk(
            "spec common_specu: adding speculative implementation 'ngram-simple'\n\
             srv    load_model: speculative decoding context initialized\n\
             task 1 | draft acceptance = 0.50000 ( 1 accepted / 2 generated)\n",
        );
        for load in p.loads.values() {
            assert!(load.speculative.is_none());
            assert!(load.draft_accepted.is_none());
            assert!(load.draft_generated.is_none());
        }
    }

    #[test]
    fn bytes_split_mid_character_and_rotation_with_equal_or_larger_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("server.log");
        let sample = "msg=\"starting llama-server\" args=\"--port 6000\"\nDevice 0: 显卡, compute capability 7.5\r\n";
        let split = sample.find('显').unwrap() + 1;
        let mut file = File::create(&path).unwrap();
        file.write_all(&sample.as_bytes()[..split]).unwrap();
        let mut parser = LogParser::default();
        parser.poll_file(&path);
        assert!(parser.ok);
        assert!(parser.get_load(6000).unwrap().device.is_none());

        file.write_all(&sample.as_bytes()[split..]).unwrap();
        parser.poll_file(&path);
        assert_eq!(
            parser.get_load(6000).unwrap().device.as_deref(),
            Some("显卡 (CUDA SM 7.5)")
        );

        drop(file);
        let rotated = sample.replace("6000", "6001") + "llama-server started in 1.5 seconds\n";
        std::fs::write(&path, rotated).unwrap();
        parser.poll_file(&path);
        assert_eq!(parser.current_port, Some(6001));
        assert_eq!(parser.get_load(6001).unwrap().load_seconds, Some(1.5));
        assert!(parser.get_load(6000).is_none());
    }

    #[test]
    fn discards_overlong_lines_and_clears_reused_task_ids() {
        let mut parser = LogParser::default();
        let start = "msg=\"starting llama-server\" args=\"--port 6000\"\n";
        parser.ingest_chunk(start);
        parser.ingest_chunk(&"a".repeat(MAX_LINE_BYTES + 1));
        parser.ingest_chunk("task 7 | cached n_tokens = 40\n");
        assert!(parser.get_task(6000, 7).is_none());
        parser.ingest_chunk("task 7 | cached n_tokens = 20\n");
        assert_eq!(parser.get_task(6000, 7).unwrap().cached, Some(20));
        parser.ingest_chunk(start);
        assert!(parser.get_task(6000, 7).is_none());
    }

    #[test]
    fn avoids_guessing_where_concurrent_runner_messages_came_from() {
        let mut parser = LogParser::default();
        parser.set_observed_ports([6000, 6001].into_iter());
        parser.ingest_chunk(
            "msg=\"starting llama-server\" args=\"--port 6001\"\ntask 7 | cached n_tokens = 40\n",
        );
        assert!(parser.get_task(6001, 7).is_none());
        parser.set_observed_ports([6001, 6001].into_iter());
        parser.ingest_chunk("task 7 | cached n_tokens = 30\n");
        assert_eq!(parser.get_task(6001, 7).unwrap().cached, Some(30));
    }
}
