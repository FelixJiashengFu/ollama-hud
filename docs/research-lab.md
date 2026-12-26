# Research Lab

[简体中文](#研究实验室) · [Measurement handbook](lab-methods.md) · [Request evidence](draft-telemetry.md) · [Benchmarks](../PERF.md)

## Run your first pair

1. Start Ollama locally and verify the exact model tag with `ollama list`. Start `ollama-hud serve --open`, or select **Running Ollama** in Desktop. The Rust engine serves the interface and all chart code locally. A static site or replay session can inspect a published experiment without an inference service.
2. Press **Alt+L**, open **Research Lab** in the toolbar, or use the A/B button in Bench Lab. The **New experiment** form offers only available engines. Viewing a saved result or opening `#research` never starts inference.
3. Choose **N-gram A/B**, one local model, a synthetic task and a context. A short JSON edit makes a useful first check because the expected object is known. Review the prompt, token cap, warmups, number of requests and resource limits, then start. The model can load once per arm, so a full run can take much longer than one generation.
4. The scheduler alternates OFF → ON, then ON → OFF. Within a round, both arms see the same ordered task block. The next round rotates the first task. A new process warms the model before each arm. With two or more warmups, a repetitive passage exercises the drafting path. The first short warmup alone may miss expensive one-time work.
5. In **Speculation**, a point above 1× completed sooner with drafting. Select a point or focus it and press Enter to see both requests, output evidence, the time breakdown and measured settings. Use the filters and chart range controls to narrow a comparison. Zero proposals and unknown counts stay outside the acceptance axis. A real 0% requires at least one rejected proposal and no accepted tokens.
6. Inspect **Output quality** before adopting a setting. A fixed-length prefix may be identical in both arms while failing a full-copy task. Compare the individual ratios and the two run orders, not just the fastest trial. In **Experiments**, export JSON for nested evidence, CSV for analysis, a clean configuration for reproduction, or an offline HTML report. Each chart supports SVG and PNG.

The interface uses a local queue. Pause releases the private engine, retains completed batches and starts a new measurement segment on resume. After an interrupted process, reopen the same data directory to resume. A pair split across segments is ineligible, and a resumed stress test cannot establish uninterrupted drift. Cancel retains completed results. A safety stop preserves the journal. Resolve the reported resource issue and clone the configuration for a fresh run.

## What is measured

[The eight-level edit sweep](https://felixjiashengfu.github.io/ollama-hud/#edits) includes validated tasks with and without candidates. [The native rejection case](https://felixjiashengfu.github.io/ollama-hud/#rejected) has 48 measured points at 0% acceptance. Switch pairs in the detail header to inspect coincident coordinates. The selector follows the current filter, and long lists use a moving window.

The read-only examples open directly at [18 tasks](https://felixjiashengfu.github.io/ollama-hud/#research), [input length](https://felixjiashengfu.github.io/ollama-hud/#prefill) and [output format](https://felixjiashengfu.github.io/ollama-hud/#format). The [four-flight recording](https://felixjiashengfu.github.io/ollama-hud/?recording=drafts) exposes individual tasks without a baseline. In a live Lab, choose **Formatting control** for copy and edit, **Controlled edits · plain text** for the eight requested edit proportions, or compare **Code refactor** with **Refactor · require signature**. Inspect both arms in Output quality.

**All timed pairs** includes verified measurements even when a reply stopped early. A dagger (†) marks a task group whose output equivalence could not be confirmed. **Groups passing task checks** retains only complete comparison groups whose paired answers all passed a task-specific validator at equal output lengths. It excludes groups assessed only by open-text constraints. It does not cherry-pick successful pairs within an otherwise unsuccessful group. The selector changes the Speculation view. Whole-study JSON and CSV exports always retain failures and exclusions.

For an ambiguous request, inspect **Evidence by source**. The Lab keeps separate typed readings when a runner provides multiple counters. A task log, an interval of Prometheus counters and a change in speculative statistics sometimes disagree. The per-request acceptance field then stays unavailable. Older captures may lack the individual readings. [A real checkpoint example](../tests/fixtures/ollama-0.40.21-ornith.json) records 34/48 in the task report and a cumulative change of 35/48.

**Requests & timeline** shows HUD dispatch to the terminal event, split at the first nonempty streamed text. Loading during a timed request, prompt evaluation and decoding use the backend's duration fields. They do not have independently observed start offsets. The timeline does not concatenate these durations or guess backend queue time. Model startup, preloading, warmup, cache preparation, post-request meter sampling and disk writes are outside the timed request. Each record identifies its load cycle.

**Draft analysis** reconciles task and slot IDs, response timing counters, optional trace lines and paired snapshots of the same idle private runner. Enable **Step tracing** on the temporary engine to request per-step lengths. Use the same tracing option for both arms. Missing or conflicting traces cannot support a proposed-length histogram. Per-position accepted counts are not per-position acceptance probabilities without corresponding proposal counts. A terminal target token or stop marker can make accepted tokens per step different from emitted tokens per step. The speculator's acceptance bookkeeping time is not the duration of target-model verification.

**Models** plots parameter count, quantization, generated tokens/s, characters/s, bytes/s and latency. Peak runner RSS, device-wide VRAM and Ollama's own allocation estimate are distinct. A faster tokenizer is not necessarily a faster task. Use the output checks and fixed task time. The three-objective frontier minimizes sampled peak RSS and median latency and maximizes median visible characters/s within comparable groups. The frontier does not rank correctness.

**Context & KV** separates the configured limit, actual input, reused prefix, slot occupancy and allocated buffers. For a supported dense GQA model with explicit K/V widths, the idealized f16 cache term in bytes is `2 × layers × KV heads × (K width + V width) × context × slots`. This excludes padding, runtime workspace and model weights. Hybrid, recurrent, windowed and unrecognized layouts receive no generic estimate. Reservation is not live occupancy. An unshifted token budget is the configured context minus input and decoded tokens; it is not a promise of further generation.

**Energy** uses time-aligned samples with explicit source and coverage. On a uniquely identified NVIDIA device, board energy is the trapezoidal integral of `nvidia-smi` GPU 0 power, interpolated at both boundaries. Readings must bracket the request, include at least two in-window samples and have no gap above 0.6 s. On Linux a readable Intel RAPL package-0 counter can supply a separate endpoint difference. Interrupted counters or incompatible scopes suppress comparisons. No power is inferred from token rate. The total of available channels excludes unmeasured components. Idle draw is retained, other processes can affect sensors, and simultaneous requests receive no individual energy. See [NVIDIA telemetry](https://docs.nvidia.com/deploy/nvidia-smi/index.html).

**Diagnostics** distinguishes observations, hypotheses and unavailable sensors. A hot board alone is not evidence of throttling. Per-request and whole-system counters can have different scopes. CPU wattage is unavailable on the measured Windows machine. Windows page-file occupancy is read in pages and converted to MiB, separate from commit and paging rate. See [Microsoft's field definitions](https://learn.microsoft.com/windows/win32/api/psapi/ns-psapi-enum_page_file_information). Apple Silicon shares physical memory. When present, kernel pressure level, power-management limits and IOAccelerator activity are separate signals. No tool requests administrator credentials. Inaccessible sensors remain N/A.

## Controls and safety

The default path uses the installed Ollama executable and a private loopback server with cloud and pruning disabled. The main Ollama instance only supplies its version and model inventory. Model name and digest must agree in the private library. A model with a fixed thinking prefix can use its output budget before the answer even when thinking is requested off. Check the template and the task validator. Optional **llama-server** mode is limited to detected bundled builds and local dense Qwen3 text GGUF weights. It uses a versioned direct ChatML template and the native completion stream. Treat it as a separate backend. An executable, model path, shell argument or URL cannot be supplied through an experiment upload.

The context limit is per slot. More concurrent slots cost memory. A primed prefix moves work into a separate request; inspect the actual reused count and `cache_prepare_ms` before relying on a warm-cache recommendation. The unprimed Ollama setting still allows its runner to retain template tokens. Quantized KV requires Flash Attention. Custom lookup length, draft length and minimum hits are exposed only on the direct backend. See [Ollama's concurrency, Flash Attention and cache settings](https://docs.ollama.com/faq) and [llama.cpp speculation](https://github.com/ggml-org/llama.cpp/blob/master/docs/speculative.md).

- The machine-wide study lease serializes Lab runs for the current user. Other software may still be using the device. No test unloads another client's model. Only the process group or job created by the Lab is stopped.
- Admission checks require spare host memory and consider the model file, device headroom and a cache allowance. Unknown layouts use conservative admission reserves, never a reported measurement. A delayed driver release can trigger a bounded wait. A user RSS cap is a sampled stop threshold, not an OS-enforced allocation limit.
- During a run the Lab stops on critically low available RAM, a sustained page-file increase over 768 MiB, a reported critical OS pressure level, excessive GPU heat, a lost active safety sensor or the study time limit. The GPU thresholds are three readings at or above 85 °C or a single reading at or above 90 °C. These are application guardrails, not device specifications.
- Study files live under `experiments-v1` in the HUD data directory. One small metadata file and a bounded batch journal preserve progress. Maximums are 4,096 measured requests and 32 MiB per study, 256 studies and a 512 MiB history budget. Export completed work and archive its study directory before reaching the limit. Nothing is automatically uploaded. Raw model output is off by default. Check notes, outputs, timestamps and device identity before sharing.
- **Auto-tuning** screens nearby profiles with two measured rounds and tests the selected challenger against the supplied configuration again. It only recommends a repeatable gain with comparable outputs. For a recommendation, export `recommended.json` and run `ollama-hud lab --config recommended.json`. Reusing the original configuration rolls back the experiment. These commands never change Ollama's permanent settings. Warm benchmarks cannot optimize idle eviction, so keep-alive remains a manual choice.

## Command line and API

```sh
ollama-hud lab --catalog
ollama-hud lab --config experiment.json --output results.json --csv results.csv
ollama-hud lab --resume STUDY_ID --output resumed.json
ollama-hud lab --export STUDY_ID --output rechecked.json --csv rechecked.csv
python tests/audit_lab.py rechecked.json --with-csv
```

To run against a separate, already installed model library, pass `--models /path/to/models` to `lab --catalog`, `lab --config` or `lab --resume`. This starts a loopback-only catalog for that invocation. It does not change the system's Ollama settings. The directory is a CLI argument. Imported experiments cannot set paths. `lab --export` reads the journal without launching an engine. An ordinary `launch` keeps a private log and checks it every five seconds, starting a fresh observation window at 64 MiB. A request spanning a reset can have unknown attribution.

Minimal configuration for a single installed model. Replace the tag when needed.

```json
{"name":"JSON edit","models":["qwen3:8b"],"mode":"ab","contexts":[2048],"workloads":["json"],"repeats":6,"warmups":2,"max_tokens":128,"seed":42,"temperature":0,"trace":true}
```

CLI progress goes to stderr. Outputs must be new files. Press Ctrl+C once to pause. Use the same `--data-dir` for CLI and web when sharing a local journal. An exported v1 JSON can be supplied instead of a config for a **new** run. A rerun still needs matching installed models. Recheck digest and environment before comparing.

| Loopback path | Purpose |
| --- | --- |
| `GET /api/drafts` and `/api/drafts.csv` | Bounded task history, `?limit=1..500`. Replay exposes only the current recorded frame. |
| `GET /api/lab/capabilities` | Installed model and backend capabilities. No downloads. |
| `GET /api/lab/experiments` | Lightweight history and job states. |
| `POST /api/lab/experiments` | Validate and enqueue a synthetic workload configuration. |
| `GET /api/lab/experiments/{id}` | Recomputed JSON summaries and measurements. Add `/csv` for request CSV, or `/raw` to omit the derived summary. |
| `POST /api/lab/experiments/{id}` | Use `action` equal to `pause`, `resume`, `cancel`, `edit`, `baseline` or `favorite`. |
| `POST /api/lab/plan` | [Estimate net batch savings](batch-planner.md) for a completed study or an embedded example. |
| `POST /api/lab/compare` | Compare `baseline` and `candidate` IDs with `threshold_pct`. |
| `POST /api/lab/combine` | Temporary view of 2–6 completed experiments via `ids`. Checks source status, scheduled rows, hardware, versions, duplicate IDs and pairing. |
| `POST /api/lab/import` | New local copy of one export. Summaries are recomputed. Legacy `perf_spec.py` timings remain unverified. |

## 研究实验室

**[批次规划](batch-planner.md)**。从「投机建议」进入，用本机 A/B 结果估算启动和预热成本。[在线示例](https://felixjiashengfu.github.io/ollama-hud/#planner)可查看已保存的三个批量。

**查看重合的点**。[八档修改实验](https://felixjiashengfu.github.io/ollama-hud/#edits)中全部改写的任务没有候选。[原生全拒绝实验](https://felixjiashengfu.github.io/ollama-hud/#rejected)中每组都有草稿，采纳率为 0%。点选散点后用详情顶部的选择器逐对查看，同一个筛选范围内的点即使重合也能查看原始记录。

**格式与输出要求**。可先看[原提示词和纯文本指令的对照](https://felixjiashengfu.github.io/ollama-hud/#format)。本机「新建实验」可选「格式对照 · 输出 512 token」复测复制与单数字修改，展开「指定修改比例 · 纯文本」可选八种修改程度。代码题可同时勾选普通版本和明确函数签名的版本。两者使用相同的受限语法和固定用例。

**任务校验与计时**。默认保留有效计时配对，包括已经截断的回答。† 表示该组未能确认等价完成任务。选择「仅任务校验全通过的组」，只保留每一轮都等长、两份回答都通过任务专用校验的整组数据。开放式文本只能检查可测约束，不计入该视图。完整导出仍保留全部记录。在请求详情中展开「各来源独立读数」可查看不同计数器的结果。冲突时采纳率显示 N/A。[9B 实机样本](../tests/fixtures/ollama-0.40.21-ornith.json)中的单任务报告为 34/48，运行器累计差分为 35/48。

**指定其他模型库**。在 `lab --catalog`、`lab --config` 或 `lab --resume` 后追加 `--models "模型库目录"`，可通过临时本地服务读取指定的已安装模型。不会修改已有 Ollama 的长期配置。导入的实验不能指定路径。`lab --export` 只读实验记录。独立引擎每 5 秒检查其临时日志是否达到 64 MiB，达到后重新开始观测窗口。跨越窗口边界的请求可能无法归属。

**第一次运行**。启动本机 Ollama，确认 `ollama list` 中已有要测的模型。在网页或桌面窗口按 **Alt+L**，也可以从「基准实验室」进入「投机解码性能基准测试」。选择本机模型和任务。建议先测 JSON 修改，展开提示词确认目标字段，再检查上下文、生成上限、时间和内存限制。静态演示和回放模式可查看已发布的真实样本，不能启动新的推理。

**读图**。横坐标是接受的草稿 token 数除以提出数。纵坐标是同轮关闭耗时除以开启耗时。高于 1× 表示开启后更快。没有候选的请求与全部拒绝的请求分开统计。点选散点或用方向键和 Enter 打开原始 A/B 请求及时间线。核对实际缓存命中、输出长度和任务检查。逐字相同只表明两次文本一致。流程中能确定位置的是客户端发出请求、首段可见文本和末条响应。其他阶段的时长来自后端，可能相互重叠，不能直接相加。

**复测**。按轮交替先关后开、先开后关，同轮两组的任务顺序一致。每轮轮换起始任务。两次预热包含一段重复文本，以触发草稿验证路径。预加载模型、预热、缓存准备、等待传感器末次采样和写盘均在计时区间之外。资源采样在推理期间持续进行。模型模板若固定带有思考前缀，即便请求关闭思考，输出也可能在正式回答前被截断。务必核对实际任务结果。

**能力边界**。默认使用官方 Ollama 的本机副本，在单独端口串行运行。直接调用自带 llama-server 仅支持已核验的本地 Qwen3 稠密文本 GGUF 组合，使用单独版本的模板。它能设置更细的 N-gram 查找长度、草稿长度和最少命中次数。两种后端分开比较。KV 量化要求开启 Flash Attention。前缀预热把工作前移，只有后续确实复用相同前缀时才有参考价值。未预热也可能复用模板，真实命中数单列。自动调优每个候选先测两轮，再独立复测默认配置与候选配置。导出建议后可用上方命令运行，重新选择原配置即可恢复。不会修改长期设置。

**资源与安全**。主机工作集、整卡显存、KV 分配量、实际输入和槽位占用分别展示。仅在模型布局和 K/V 维度适用时计算理论缓存。NVIDIA 能耗是对实测整卡功率的时间积分，保留空闲功率和其他进程的影响。CPU 能耗依赖可读的 Linux RAPL 计数。缺少通道、时间覆盖不足或请求并行时不分摊能耗。Windows 页文件占用不是提交量。Apple Silicon 统一内存不会再计作一份独立显存。出现严重内存压力、持续换页增长、过热或之前可用的保护传感器掉线时会停止并保存已有结果。

**历史与恢复**。每个实验的上限为 4,096 条请求和 32 MiB，历史上限为 256 项及 512 MiB。达到限制前请导出并归档旧实验。暂停会释放实验进程，恢复时重查环境。中断两侧的请求不组成有效配对，分段压力测试也不计算连续衰减。可以导入旧版 `perf_spec.py` 结果查看计时，但缺少归属证据的历史数据不会生成新散点。多选 2–6 个实验可做临时对比，不改写原文件。输出正文默认不保存，公开前请检查备注、设备信息和自愿保留的模型输出。
