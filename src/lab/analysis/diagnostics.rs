//! Explainable indicators, not a classifier. A common high-utilization pattern
//! is not proof of a hardware bottleneck. Absent signals remain unavailable.
use super::groups::success;
use super::stats::{context_matches, finite, median, pct, positive, reading};
use super::{header, lang, records, text};
use serde_json::{Value, json};
use std::collections::BTreeMap;

type Words = (&'static str, &'static str);

struct Indicator {
    code: &'static str,
    title: Words,
    unit: &'static str,
    observed: Option<f64>,
    direct: bool,
    alert: bool,
    rationale: Words,
    action: Words,
    validation: Words,
    scope: Words,
}

impl Indicator {
    fn value(self) -> Value {
        let (status, confidence) = match (self.observed, self.alert, self.direct) {
            (None, _, _) => ("unavailable", "none"),
            (_, false, _) => ("clear", "medium"),
            (_, true, true) => ("observed", "high"),
            (_, true, false) => ("inferred", "medium"),
        };
        let label = |(en, zh): Words| lang(en, zh);
        json!({
            "code":self.code,"title":label(self.title),"observed":self.observed,"unit":self.unit,
            "status": status,"confidence":confidence,"rationale":label(self.rationale),
            "action":label(self.action),"validation":label(self.validation),"scope":label(self.scope)
        })
    }
}

const HOST: Words = ("Whole host, including other programs", "整机，含其他进程");
const GPU: Words = (
    "Entire GPU, including other programs",
    "整块显卡，含其他进程",
);
const REQUESTS: Words = ("Successful requests", "成功请求");
const PAIRED: Words = ("Matched warm requests", "条件匹配的预热请求");

/// Compare the smallest with largest setting on one axis. Suppress a trade-off
/// claim unless input, output, arm, cache observations and other controls match.
fn ttft_delta(rows: &[&Value], axis: &str) -> Option<f64> {
    let mut sets = BTreeMap::<String, BTreeMap<u64, Vec<f64>>>::new();
    for r in rows {
        if r["verified"] != true || !context_matches(r) {
            continue;
        }
        let Some(x) = r[axis].as_u64() else { continue };
        let Some(y) = positive(&r["ttft_ms"]) else {
            continue;
        };
        if text(r, "prompt_hash").is_none()
            || r["cached_tokens"].is_null()
            || r["decoded"].is_null()
        {
            continue;
        }
        let mut h = header(r);
        h[axis] = Value::Null;
        if let Some(params) = h["params"].as_object_mut() {
            params.remove(axis);
        }
        let key = json!([
            h,
            r["arm"],
            r["cached_tokens"],
            r["prompt_tokens"],
            r["decoded"]
        ])
        .to_string();
        sets.entry(key).or_default().entry(x).or_default().push(y);
    }
    sets.values()
        .filter_map(|s| {
            let (&lo, a) = s.first_key_value()?;
            let (&hi, b) = s.last_key_value()?;
            if hi == lo || a.len().min(b.len()) < 3 {
                return None;
            }
            let baseline = median(a.iter().copied())?;
            let candidate = median(b.iter().copied())?;
            pct(candidate - baseline, baseline)
        })
        .reduce(f64::max)
}

pub(super) fn evaluate(experiment: &Value, comparisons: &[Value], stress: &Value) -> Vec<Value> {
    let ok: Vec<_> = records(experiment).iter().filter(|r| success(r)).collect();
    let usage = |k: &str| {
        let data: Vec<_> = ok
            .iter()
            .filter_map(|r| reading(&r[k]).filter(|v| *v <= 100.0))
            .collect();
        if data.len() < 3 {
            None
        } else {
            median(data.into_iter())
        }
    };
    let phase = |key: &str| {
        median(ok.iter().filter_map(|r| {
            pct(reading(&r[key])?, positive(&r["wall_ms"])?).filter(|v| *v <= 100.0)
        }))
    };
    let cpu = usage("cpu_pct");
    let gpu = usage("gpu_pct");
    let free = ok
        .iter()
        .filter_map(|r| reading(&r["min_available_mib"]))
        .reduce(f64::min);
    let swap = finite(&stress["swap_growth_mib"]);
    let occupancy = ok
        .iter()
        .filter_map(|r| {
            let limit = positive(&r["observed"]["slot_context"])
                .or_else(|| positive(&r["effective_ctx"]))
                .or_else(|| positive(&r["ctx"]))?;
            pct(reading(&r["context_used"])?, limit)
        })
        .reduce(f64::max);
    let context = ttft_delta(&ok, "ctx");
    let prefill = phase("prefill_ms");
    let loading = phase("request_load_ms");
    let offloaded = ok
        .iter()
        .filter_map(|r| {
            pct(
                reading(&r["offloaded_layers"])?,
                positive(&r["total_layers"])?,
            )
            .filter(|v| *v <= 100.0)
        })
        .reduce(f64::min);
    let acceptance = comparisons
        .iter()
        .filter(|g| g["proposed"].as_u64().is_some_and(|n| n >= 32))
        .filter_map(|g| reading(&g["weighted_acceptance_pct"]))
        .reduce(f64::min);
    let penalty = comparisons
        .iter()
        .filter(|g| g["n"].as_u64().is_some_and(|n| n >= 5) && g["parallel"] == 1)
        .filter_map(|g| finite(&g["latency_reduction_pct"]["median"]).map(|n| -n))
        .reduce(f64::max);
    let parallel = ttft_delta(&ok, "parallel");
    let queue = median(ok.iter().filter_map(|r| reading(&r["queue_ms"])));
    let thermal = ok
        .iter()
        .filter_map(|r| r["thermal_pressure"].as_bool())
        .map(|v| if v { 1.0 } else { 0.0 })
        .reduce(f64::max);
    let warm: Vec<_> = ok
        .iter()
        .filter(|r| r["params"]["cache"] == "warm")
        .filter_map(|r| r["cached_tokens"].as_u64())
        .collect();
    let misses = if warm.len() >= 3 {
        pct(
            warm.iter().filter(|x| **x == 0).count() as f64,
            warm.len() as f64,
        )
    } else {
        None
    };
    let memory =
        finite(&stress["memory_growth_mib"]).filter(|_| stress["possible_leak"].is_boolean());
    [
        Indicator {
            code:"cpu", title:("CPU saturation","CPU 饱和风险"),unit:"%",observed:cpu,
            alert:cpu.is_some_and(|v| v>=90.0),direct:false,scope:HOST,
            rationale:("At least three readings, median ≥90%. Other processes may be busy.",
                "至少三条读数，中位数达到 90%。其他进程也会占用 CPU。"),
            action:("Vary CPU threads with fixed GPU placement.","固定 GPU 分配并改变 CPU 线程数。"),
            validation:("Compare throughput and first-token time under similar background load.","在相近后台负载下比较吞吐量与首词元时间。"),
        },
        Indicator {
            code:"gpu", title:("GPU saturation","GPU 饱和风险"),unit:"%",observed:gpu,
            alert:gpu.is_some_and(|v| v>=90.0),direct:false,scope:GPU,
            rationale:("At least three readings, median ≥90%. Busy time cannot identify the limiting GPU unit.",
                "至少三条读数，中位数达到 90%。忙碌时间无法定位 GPU 内部瓶颈。"),
            action:("Vary batch size or simultaneous requests one at a time.","单独调整批大小或并发数。"),
            validation:("Check aggregate throughput and tail latency together.","同时比较总吞吐量与尾延迟。"),
        },
        Indicator {
            code:"bandwidth", title:("Memory bandwidth","内存带宽"),unit:"%",observed:None,
            alert:false,direct:false,scope:GPU,
            rationale:("No direct bandwidth or roofline measurement. Low token rate cannot diagnose bandwidth.",
                "缺少直接带宽或性能上界测量。仅凭词元速度无法判断带宽瓶颈。"),
            action:("Collect hardware memory-controller counters with a compatible profiler.","使用兼容分析器采集硬件内存控制器计数。"),
            validation:("Compare measured traffic with sustained bandwidth on the same device.","对照同设备的实测流量和可持续带宽。"),
        },
        Indicator {
            code:"memory",title:("Available RAM","可用内存"),unit:"MiB",observed:free,
            alert:free.is_some_and(|v| v<1024.0),direct:true,scope:HOST,
            rationale:("Minimum available RAM below 1 GiB leaves little headroom. This is not an OS pressure level.",
                "最低可用内存小于 1 GiB 时余量很少。该值不代表系统压力级别。"),
            action:("Reduce context size or concurrent slots.","降低上下文长度或并发槽位数。"),
            validation:("Repeat while watching available RAM and swap growth.","复测时观察可用内存与交换空间增量。"),
        },
        Indicator {
            code:"swap",title:("Swap growth","交换空间增长"),unit:"MiB",observed:swap,
            alert:swap.is_some_and(|v| v>128.0),direct:false,scope:HOST,
            rationale:("Over 128 MiB growth between sustained-test windows. Allocation alone does not prove active paging.",
                "持续测试前后窗口增量超过 128 MiB。分配量无法证明持续换页。"),
            action:("Lower context or parallelism and isolate background activity.","缩短上下文或降低并发，并控制后台负载。"),
            validation:("Look for reduced growth and page-in activity over equal intervals.","在等长时间窗内比较增量与页面读入。"),
        },
        Indicator {
            code:"kv",title:("Context and KV headroom","上下文与 KV 余量"),unit:"%",observed:occupancy,
            alert:occupancy.is_some_and(|v| v>=90.0),direct:false,scope:REQUESTS,
            rationale:("Peak tokens ≥90% of the observed slot limit, or requested limit if unavailable. This does not measure occupied KV bytes.",
                "最大已用词元达到实测槽位上限的 90%，缺少实测上限时采用请求上限。该比率不等于 KV 实占字节。"),
            action:("Trim input or increase context only with sufficient memory.","精简输入，或在内存充足时增大上下文。"),
            validation:("Verify remaining tokens and check for truncation.","检查剩余词元和截断情况。"),
        },
        Indicator {
            code:"context",title:("Context overhead","上下文开销"),unit:"%",observed:context,
            alert:context.is_some_and(|v| v>10.0),direct:false,scope:REQUESTS,
            rationale:("Largest median TTFT rise above 10% from smallest to largest context with matched tasks, ≥3 per setting.",
                "任务匹配且各设置至少三次时，从最小到最大上下文的首词元时间中位数最大增幅超过 10%。"),
            action:("Select the smallest context fitting input and intended output.","选择能容纳输入与目标输出的最小上下文。"),
            validation:("Repeat with constant prompt, cache state and output length.","固定提示词、缓存状态和输出长度后复测。"),
        },
        Indicator {
            code:"prefill",title:("Prompt processing share","提示词处理占比"),unit:"%",observed:prefill,
            alert:prefill.is_some_and(|v| v>50.0),direct:true,scope:REQUESTS,
            rationale:("Median reported prefill exceeds half of request wall time. Long or uncached input can dominate.",
                "预填充时间中位占比超过请求耗时的一半。长输入或缓存未命中可能主导延迟。"),
            action:("Shorten prompts or reuse a stable prefix.","缩短提示词或复用固定前缀。"),
            validation:("Compare prefill time and cache counts on identical questions.","对相同问题比较预填充耗时和缓存计数。"),
        },
        Indicator {
            code:"loading",title:("In-request loading","请求内加载"),unit:"%",observed:loading,
            alert:loading.is_some_and(|v| v>25.0),direct:true,scope:REQUESTS,
            rationale:("Median request load share >25%. Separate preload time is excluded.",
                "请求内加载时间中位占比超过 25%，独立预加载时间不计入。"),
            action:("Preload or extend keep-alive if memory allows.","内存允许时预加载或延长驻留时间。"),
            validation:("Compare cold and warm latency, including any startup cost.","对比冷启动和预热延迟，同时记录启动成本。"),
        },
        Indicator {
            code:"offload",title:("GPU layer placement","GPU 层分配"),unit:"%",observed:offloaded,
            alert:offloaded.is_some_and(|v| v<100.0),direct:false,scope:REQUESTS,
            rationale:("Minimum offloaded layer share below 100%. CPU execution may be intentional or necessary.",
                "最低 GPU 层比例小于 100%。CPU 执行可能符合预期或受硬件限制。"),
            action:("Compare placement within the available VRAM budget.","在显存预算内对比不同分配方案。"),
            validation:("Confirm layers in the runner log and compare wall time.","在运行器日志中核实层数并比较总耗时。"),
        },
        Indicator {
            code:"acceptance",title:("Draft rejection burden","草稿拒绝负担"),unit:"%",observed:acceptance,
            alert:acceptance.is_some_and(|v| v<25.0),direct:true,scope:PAIRED,
            rationale:("Lowest weighted acceptance below 25% among groups with ≥32 proposals. This is not a speed threshold.",
                "至少有 32 个提案的组中，最低加权接受率不足 25%。此阈值不判断加速效果。"),
            action:("Check repetition and try a shorter draft.","检查重复程度并测试较短草稿。"),
            validation:("Judge gain only from matched wall times and output checks.","只用配对耗时和输出校验判断获益。"),
        },
        Indicator {
            code:"speculation",title:("Speculation latency change","投机解码延迟变化"),unit:"%",observed:penalty,
            alert:penalty.is_some_and(|v| v>3.0),direct:false,scope:PAIRED,
            rationale:("Maximum median wall-time increase >3% among serial groups with ≥5 pairs. Output length may also vary.",
                "至少五组串行配对的任务中，耗时中位最大增幅超过 3%。输出长度也可能变化。"),
            action:("Compare OFF with shorter drafts after confirming equivalent output.","确认输出等价后比较关闭与短草稿配置。"),
            validation:("Repeat AB and BA and review the interval on the speed ratio.","交替复测 AB 和 BA 并查看加速倍数区间。"),
        },
        Indicator {
            code:"parallel",title:("Concurrent latency cost","并发延迟代价"),unit:"%",observed:parallel,
            alert:parallel.is_some_and(|v| v>25.0),direct:false,scope:REQUESTS,
            rationale:("Largest median TTFT rise >25% across matched request widths, ≥3 per width.",
                "在各并发档位至少三次匹配请求中，首词元时间中位数最大增幅超过 25%。"),
            action:("Reduce parallelism for interactive workloads.","交互任务可减少并发数。"),
            validation:("Check first-token latency and aggregate batch throughput separately.","分别检查首词元延迟与整批吞吐量。"),
        },
        Indicator {
            code:"queue",title:("HUD queue wait","HUD 排队时间"),unit:"ms",observed:queue,
            alert:queue.is_some_and(|v| v>100.0),direct:true,scope:REQUESTS,
            rationale:("Median local dispatch wait >100 ms. Backend queue time is unknown.",
                "本地调度等待中位数超过 100 毫秒。后端排队时间未知。"),
            action:("Tune submission rate or local concurrency.","调整提交频率或本地并发数。"),
            validation:("Measure wait and service time separately.","分别测量等待与执行时间。"),
        },
        Indicator {
            code:"thermal",title:("Thermal pressure risk","热压力风险"),unit:"",observed:thermal,
            alert:thermal==Some(1.0),direct:false,scope:HOST,
            rationale:("1 indicates an OS speed-limit signal. Temperature or slowdown alone cannot establish thermal throttling.",
                "1 表示系统报告限速信号。温度或减速本身不能证明热降频。"),
            action:("Pause stress testing if the thermal signal is active.","出现热保护信号时暂停压力测试。"),
            validation:("Resume after recovery and verify throttle flags at matched load.","恢复后在相近负载下核对降频标志。"),
        },
        Indicator {
            code:"cache",title:("Warm requests without cache hits","预热后无缓存命中"),unit:"%",observed:misses,
            alert:misses.is_some_and(|v| v>50.0),direct:false,scope:REQUESTS,
            rationale:("More than half of ≥3 warm requests report zero reused tokens. Slot changes can evict a prefix.",
                "至少三次预热请求中超过一半报告零复用。槽位变化可能导致前缀被淘汰。"),
            action:("Keep the prefix stable and test a single slot.","固定前缀并测试单槽位。"),
            validation:("Compare measured cache counts and prefill against cold requests.","用冷请求对照缓存计数和预填充时间。"),
        },
        Indicator {
            code:"growth",title:("Runner working-set growth","运行器工作集增长"),unit:"MiB",observed:memory,
            alert:stress["possible_leak"]==true,direct:false,scope:("Sustained run","持续测试"),
            rationale:("Increasing window medians and >128 MiB and >10% growth. Allocator caching may mimic a leak.",
                "多个窗口中位数持续上升且增量超过 128 MiB 和 10%。分配器缓存可能造成类似表现。"),
            action:("Repeat with fixed context, cache and concurrency.","固定上下文、缓存和并发后复测。"),
            validation:("Look for a plateau over longer safe runs before suspecting a leak.","在安全的长时测试中检查是否趋于稳定，避免误判泄漏。"),
        },
    ].into_iter().map(Indicator::value).collect()
}
