use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::drafts::DraftStats;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LinkStatus {
    pub ok: bool,
    pub version: Option<String>,
    pub err: Option<String>,
    pub since: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GpuInfo {
    pub index: usize,
    pub name: Option<String>,
    pub util: Option<f64>,
    pub mem_util: Option<f64>,
    pub mem_used: Option<f64>,
    pub mem_total: Option<f64>,
    pub temp: Option<f64>,
    pub power: Option<f64>,
    pub power_limit: Option<f64>,
    pub sm_clock: Option<f64>,
    pub mem_clock: Option<f64>,
    pub sm_clock_max: Option<f64>,
    pub mem_clock_max: Option<f64>,
    pub fan: Option<f64>,
    pub pstate: Option<String>,
    pub pcie_gen: Option<u32>,
    pub pcie_width: Option<u32>,
    pub reasons: Option<String>,
    pub t: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CpuTelemetry {
    pub name: Option<String>,
    pub logical: usize,
    pub metric: String,
    pub total: f64,
    pub cores: Vec<f64>,
    pub mhz: Option<u64>,
    pub power: Option<f64>,
    #[serde(rename = "energyJ")]
    pub energy_j: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MemTelemetry {
    pub load: u32,
    pub total: u64,
    pub avail: u64,
    pub commit_total: u64,
    pub commit_avail: u64,
    pub swap_total: Option<f64>,
    pub swap_used: Option<f64>,
    pub hard_faults: Option<f64>,
    pub pages_sec: Option<f64>,
    pub faults: Option<f64>,
}

// Keep exact JSON key "priv" matching sampler.ps1 / index.html
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProcessTelemetryWire {
    pub pid: u32,
    pub name: String,
    pub role: String,
    pub port: Option<u16>,
    pub cmd: Option<String>,
    pub cpu: f64,
    pub ws: u64,
    #[serde(rename = "priv")]
    pub priv_bytes: Option<u64>,
    pub threads: Option<usize>,
    pub handles: Option<usize>,
    pub started: Option<String>,
    pub io_read: Option<f64>,
    pub io_write: Option<f64>,
    pub faults: Option<f64>,
    pub peak_ws: Option<u64>,
    pub gpu_ded: Option<u64>,
    pub gpu_shared: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SystemTelemetry {
    pub t: i64,
    pub cpu: CpuTelemetry,
    pub mem: MemTelemetry,
    pub procs: Vec<ProcessTelemetryWire>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct KvCacheInfo {
    pub kind: String,
    pub mib: f64,
    pub cells: u64,
    pub layers: u32,
    pub type_k: String,
    pub type_v: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LoadInfo {
    pub port: u16,
    pub started_at: Option<i64>,
    pub load_seconds: Option<f64>,
    pub load_claimed_by: Option<String>,
    pub sys_total: Option<String>,
    pub sys_free: Option<String>,
    pub swap_free: Option<String>,
    pub gpu_avail: Option<String>,
    pub backends: Vec<String>,
    pub device: Option<String>,
    pub threads: Option<u32>,
    pub threads_batch: Option<u32>,
    pub threads_max: Option<u32>,
    pub layers_gpu: Option<u32>,
    pub layers_total: Option<u32>,
    pub model: BTreeMap<String, f64>,
    pub kv: BTreeMap<String, f64>,
    pub compute: BTreeMap<String, f64>,
    pub kv_caches: Vec<KvCacheInfo>,
    pub flash_attn: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speculative: Option<String>,
    // These belong to the last task with a draft acceptance report, not the
    // active task or a running total. Some tasks do not produce a report.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_accepted: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_generated: Option<u64>,
    #[serde(rename = "mmprojMiB")]
    pub mmproj_mib: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TaskInfo {
    pub id: i64,
    pub port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot_id: Option<i64>,
    /// Time the HUD first observed this task. This is not request dispatch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<i64>,
    /// Time the HUD observed release or cancellation. Used to exclude stale
    /// terminal records when an active slot/task ID is reused.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_observed_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drafts: Option<DraftStats>,
    /// Per-slot context capacity reported with the task's new prompt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ctx: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reprocess: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pp_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pp_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tg_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tg_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancelled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EnergyPoint {
    pub t: i64,
    #[serde(rename = "gpuJ")]
    pub gpu_j: f64,
    #[serde(rename = "cpuJ")]
    pub cpu_j: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ActiveSortieView {
    pub t0: i64,
    pub t_first: Option<i64>,
    pub pp_rate: Option<f64>,
    pub task_id: Option<i64>,
    pub shifted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RunnerView {
    pub pid: u32,
    pub port: u16,
    pub cmd: String,
    pub flags: BTreeMap<String, Value>,
    pub model_blob: Option<String>,
    pub props: Option<Value>,
    pub meta: Option<Value>,
    pub slot_ok: bool,
    /// A single /slots sample, independent of the optional startup properties.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_count: Option<usize>,
    /// Only populated when every observed slot agrees on a boolean.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_speculative: Option<bool>,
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
    pub sortie: Option<ActiveSortieView>,
    pub task: Option<TaskInfo>,
    /// Includes tasks not sampled by the slower /slots poller.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_tasks: Vec<TaskInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_status: Option<String>,
    pub load: Option<LoadInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SortieRecord {
    pub id: String,
    pub src: String,
    pub port: u16,
    pub task_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drafts: Option<DraftStats>,
    pub start: i64,
    pub end: i64,
    pub prompt_tokens: u64,
    pub cached: u64,
    pub decoded: u64,
    pub ttft: Option<f64>,
    pub pp_rate: Option<f64>,
    pub tg_rate: Option<f64>,
    pub total: f64,
    pub partial: bool,
    pub shifted: bool,
    pub truncated: bool,
    pub ctx_used: u64,
    pub n_ctx: Option<u64>,
    #[serde(rename = "cpuJ")]
    pub cpu_j: Option<f64>,
    #[serde(rename = "gpuJ")]
    pub gpu_j: f64,
    #[serde(rename = "energyJ")]
    pub energy_j: f64,
    pub exact: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load: Option<f64>,
    #[serde(rename = "final", skip_serializing_if = "Option::is_none")]
    pub is_final: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub processed: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefill_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decode_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tpot_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runner_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reprocess: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancelled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FlightRecord {
    pub start: i64,
    pub end: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quantization: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speculative: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drafts: Option<DraftStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefill_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decode_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wall_ms: Option<f64>,
    #[serde(default = "default_test_src")]
    pub src: String,
    pub model: Option<String>,
    #[serde(default)]
    pub cold: bool,
    pub think: Option<String>,
    pub ctx: Option<u64>,
    pub prompt_tokens: Option<u64>,
    pub decoded: Option<u64>,
    pub ttft: Option<f64>,
    pub pp_rate: Option<f64>,
    pub tg_rate: Option<f64>,
    pub tpot_ms: Option<f64>,
    pub load: Option<f64>,
    pub total: Option<f64>,
    #[serde(rename = "cpuJ")]
    pub cpu_j: Option<f64>,
    #[serde(rename = "gpuJ")]
    pub gpu_j: Option<f64>,
    #[serde(rename = "energyJ")]
    pub energy_j: Option<f64>,
    pub done_reason: Option<String>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub trunc_checked: bool,
}

fn default_test_src() -> String {
    "test".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPoint {
    pub t: i64,
    pub tps: f64,
    pub gpu: Option<f64>,
    pub mem_util: Option<f64>,
    pub cpu: Option<f64>,
    pub rcpu: Option<f64>,
    pub vram: Option<f64>,
    pub pwr: Option<f64>,
    pub cpu_pwr: Option<f64>,
    pub tot_pwr: Option<f64>,
    pub temp: Option<f64>,
    pub ram: Option<f64>,
    pub hard: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LogStatus {
    pub ok: bool,
    pub err: Option<String>,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RecorderStatus {
    pub active: bool,
    pub frames: usize,
    pub started_at: Option<i64>,
    pub duration_sec: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EngineMeta {
    pub kind: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub replay: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub playback: Option<crate::playback::PlaybackStatus>,
    pub recording: RecorderStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub t: i64,
    pub ollama: String,
    pub link: LinkStatus,
    pub models: Vec<Value>,
    pub gpus: Vec<GpuInfo>,
    pub gpu_err: Option<String>,
    pub win: Option<SystemTelemetry>,
    pub win_err: Option<String>,
    pub runners: Vec<RunnerView>,
    pub active_pid: Option<u32>,
    pub sorties: Vec<SortieRecord>,
    pub energy: EnergyPoint,
    pub log: LogStatus,
    pub hist: Option<HistoryPoint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<EngineMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ModelStats {
    pub model: String,
    pub flights: usize,
    pub total_prompt_tokens: u64,
    pub total_decoded_tokens: u64,
    pub avg_tg_rate: Option<f64>,
    pub peak_tg_rate: Option<f64>,
    pub avg_pp_rate: Option<f64>,
    pub avg_ttft: Option<f64>,
    pub total_energy_j: f64,
    pub avg_efficiency: Option<f64>,
    pub truncated_count: usize,
}
