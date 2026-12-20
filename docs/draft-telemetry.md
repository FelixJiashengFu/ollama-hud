# Reading draft evidence

For native concurrent requests the lab requires an explicit response slot, a new task in the same idle slot and a matching output length. The only per-lane fact it can infer from an entire concurrent interval is a [verified zero across the batch](lab-methods.md#attribution-and-ab-arithmetic). Unallocated positive totals remain ambiguous. In the [Ornith 9B example](../tests/fixtures/ollama-0.40.21-ornith.json), the task and global counters disagree by one accepted token. The Lab retains the disagreement as a regression fixture.

[简体中文](#如何核对草稿统计) · [Research Lab methods](lab-methods.md) · [README](../README.md)

An HTTP request, a runner task, a slot and a draft sequence have distinct identities. Start with the request ID. A runner can reuse a slot many times, and a restarted runner can reuse a port and a task number. A high acceptance ratio alone tells you nothing about how fast an equivalent request would have finished without drafting.

## Find one request

With `launch`, the process panel and runner pollers follow only the private Ollama service and its descendants. CPU, system memory and GPU board readings remain host-wide. Attaching to an existing local endpoint keeps the host-wide runner scan. Without a trusted process root, events that could belong to another runner remain ambiguous.

The optional snapshot fields `slotCount` and `slotSpeculative` come from one successful `/slots` response. Every slot must report the same boolean for a common flag. A mixed or missing sample has no common flag. The implementation shown in `load.speculative` comes from a separate startup log. Neither proves that the current request proposed drafts. Missing startup metadata is retried without delaying slot polling. A late response from a replaced poller cannot overwrite the new track.

- **Web and desktop**. Open a test flight and inspect its draft record. The last reported counts in the layer panel are retained for compatibility and may belong to an earlier task.
- **Terminal**. Run `ollama-hud tui --view drafts` or press Tab until the draft history appears. Use ↑/↓ to scroll and L to change language. The time shown is when the HUD first saw each log entry. The table includes short tasks missed by the slot sampler.
- **CLI**. Run `ollama-hud bench --model qwen3:0.6b --presets sprint --repeat 3 --json runs.json --csv runs.csv` with a locally installed model. For a dedicated Ollama instance, add `--ollama 127.0.0.1:PORT --log PATH` using its own server log. Both `bench` and `batch` accept `OLLAMA_LOG`. Automatic log selection is limited to the usual loopback HTTP endpoint on port 11434.
- **HTTP**. The Rust proxy appends `request_id`, `runner_port`, `speculative` and `drafts` to the final JSON event of a completed generation. Generated batch items have the same fields. A reused item only references its original generation through `reused_from`. In flight history, use `requestId`, `port` and `drafts`. The nested draft keys use snake_case throughout.
- **Task downloads**. Use `GET /api/drafts?limit=100` or `GET /api/drafts.csv?limit=100` from the same computer. Omit the limit to retrieve up to 500 retained log tasks, newest observation first. JSON includes `schema_version`, `source`, `status`, the pre-limit `total` and `tasks`. CSV fields ending in `_ratio` are fractions. Replay exports only the selected frame's tasks. Neither route falls back to active host data during replay. Task IDs in this window identify runner observations and have a different scope from HTTP request IDs.

## Decide whether the counters belong to this request

| Evidence | What it establishes | What can invalidate it |
| --- | --- | --- |
| `response` | Native llama-server reports `timings.draft_n` and `timings.draft_n_accepted` for this completion. | Missing, incomplete or inconsistent counts. Some builds omit both keys when no proposal was made. |
| `task_log` | A task-scoped acceptance line supplies accepted and proposed token counts. | Conflicting port, slot, task or lifecycle. A bare runner message cannot identify one of several runners. |
| `metrics_delta` | Two idle snapshots of the same private process bracket one generation. Subtracting counters can establish zero proposals, verification steps and counts by position. | Restart, reset, overlap, busy slots, mismatched output count or missing series. |
| `statistics_delta` | Consecutive cumulative speculator reports with one new begin call give attempts, sequence counts and implementation timings. | Missing baseline, more than one begin call, implementation change, reset or uncertain ownership. |

The `source` field joins agreeing sources with `+`. Confidence is categorical. `direct` denotes a request or task report, `exclusive` denotes a controlled counter delta, and `correlated` denotes a matching log window around a local HTTP call. A shared log window requires one task start and release, an exact generation-count match and no known overlap. In-process overlaps invalidate the log association even if one client cancels. External clients cannot always be detected. Prefer a private runner for research.

For native parallel requests, a response must identify a unique slot. An idle slot's task ID, a single complete task in that slot's log interval and its output count must agree. Completion order is never a substitute for these identifiers. A direct counter in the response can still stand on its own. Process-wide deltas are excluded from parallel attribution.

| Status | Interpretation |
| --- | --- |
| `measured`, proposed > 0 | Acceptance = accepted / proposed. Rejection = (proposed − accepted) / proposed. A complete rejection gives 0% acceptance. |
| `measured`, proposed = 0 | Zero candidates confirmed. Both ratios are undefined. Check the arm before interpreting a zero from a disabled engine. |
| `unavailable` | No reliable evidence. Counts are unknown. |
| `ambiguous` | Conflicting evidence, possible overlap, reset or reused identity. |
| `invalid`, `truncated`, `cancelled` | Invalid data, incomplete capture or cancelled task. Do not pool these as measured zeros. |

## Read the denominators

JSON ratios are fractions. CLI CSV columns ending in `_pct` are percentages. A draft attempt can yield no sequence. An accepted sequence can contribute only a prefix. A verification step tests a proposal in the target model. The speculator's accept callback duration `accept_ms` covers implementation bookkeeping. The target model's verification duration is unavailable without a separate timer.

- `mean_accepted_length` divides accepted draft tokens by measured verification steps. The printed runner mean can include an extra target token. The HUD never reconstructs a step count by inverting a rounded mean.
- `accepted_by_position[i]` counts steps accepting the token at position i+1. Dividing by all verification steps gives a prefix survival rate. A conditional rate at that position needs the count of proposals reaching it. Only a complete, reconciled `steps` trace supports the latter calculation.
- Let C₀ be the number of verification steps and Cₖ the number accepting at least k tokens. The number accepting exactly k equals Cₖ − Cₖ₊₁. This recovers `accepted_length_histogram`, including zero. It cannot recover the distribution of proposed lengths.
- `contribution` divides accepted tokens by returned output token IDs, including EOS if returned. For native completions, the HUD checks streamed ID count against both output counters, a clean finish without a stop string or context shift, sufficient context, and final cached tokens equal to evaluated input plus returned tokens minus one. This last check catches an early stop inside a pre-verified block. Ordinary Ollama responses lack this proof. The result then remains N/A.

Reference implementations for [response timing counters](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/server-common.cpp), [slot verification and stop handling](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/server-context.cpp), [Prometheus fields](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/server-task.cpp) and [speculator statistics](https://github.com/ggml-org/llama.cpp/blob/master/common/speculative.cpp) can change. Check the installed build. The [filtered Windows probe](../tests/fixtures/ollama-0.40.21-drafts.json) preserves measured counters and timings from Ollama 0.40.21 and its bundled llama-server, excluding prompts, completions, token IDs and model paths. Run `cargo test --locked --test drafts` and `cargo test --locked --test request` to replay the evidence and test the transport separately.

## Retention and monitoring

For a private `launch` session the HUD checks its own log every five seconds and trims it at 64 MiB. A synchronized parser can carry a confirmed load header across this cut only while the same single PID and port remain observed. It clears task state and previous draft counts and waits for a new prompt. An incomplete tail, ambiguous identity or external rotation requires fresh startup evidence. The HUD never truncates a log supplied by the user.

The parser retains up to 500 tasks. A snapshot carries up to 12 recent tasks per runner. Prometheus gauges under `ollama_hud_recent_draft_` cover completed, non-cancelled tasks in the active runner's window. Compare `measured_requests` with `requests` before interpreting totals. `acceptance_ratio` is the sum of accepted tokens divided by the sum of proposed tokens. It is omitted when the denominator is zero. These gauges have no request labels.

Flight history retains the newest 500 records. The HUD compacts a large JSONL file under a write lease and atomically replaces it. At first compaction of a pre-upgrade or damaged log it preserves a separate `flights.jsonl.before-hud-0.5.bak` if that file does not already exist. Clearing active history leaves this archive intact. Review it separately before sharing or deleting local data. Draft telemetry records counters and timing metadata. Batch output still contains requested answers, and diagnostic server logs can contain private data.

With `serve`, select a profile with `--data-dir`. With `launch`, pass `--lab-dir` to retain flight summaries as well as studies across private engine restarts. Omitting that option keeps private-engine flight history temporary and stores studies in the default profile. Desktop supplies a shared profile for both live modes.

---

# 如何核对草稿统计

[English](#reading-draft-evidence) · [研究实验室指标手册](lab-methods.md#研究实验室指标手册) · [中文说明](../README.zh-CN.md)

先定位请求 ID。一个运行器可以反复使用同一槽位，重启后还可能复用端口和任务编号。接受率只能描述采纳情况。净加速需要同条件的关闭组实测耗时。

## 查找单次请求

`launch` 模式只跟踪本次启动的 Ollama 及其子进程。另一个服务即使加载了同一份模型，也不会进入当前任务的运行器列表。CPU 总负载、整机内存、整卡功率仍可能受其他程序影响。连接已有本机服务时保留全机运行器扫描。无法确定日志属于哪个运行器时会标记为归属不明。

快照中的可选字段 `slotCount` 和 `slotSpeculative` 取自当次成功的槽位查询。所有槽位都明确报告同一布尔值时才显示统一开关。缺失、冲突、轮询失败或旧录制没有相应字段时不推断开关。启动日志提供的实现名称另见 `load.speculative`。二者均不能证明某次请求实际产生了候选。

- **网页和桌面应用**。打开试飞记录，查看该次请求的草稿统计。层与缓存面板保留最近一次报告的计数，可能来自更早的任务。
- **终端**。执行 `ollama-hud tui --view drafts`，也可按 Tab 切换到草稿统计。用 ↑/↓ 滚动，按 L 切换语言。表中时间是座舱首次读到任务日志的时刻。槽位轮询漏掉的短任务也能进入这张表。
- **命令行**。选择已安装的模型，运行 `ollama-hud bench --model qwen3:0.6b --presets sprint --repeat 3 --json runs.json --csv runs.csv`。独立实例需额外指定 `--ollama 127.0.0.1:端口 --log 匹配的日志路径`。`bench` 和 `batch` 也读取 `OLLAMA_LOG`。仅对 11434 端口的默认本机 HTTP 服务自动选择日志。
- **接口**。Rust 代理在生成完成的最后一个 JSON 事件中加入 `request_id`、`runner_port`、`speculative` 和 `drafts`。批量推理只为实际生成的项目添加这些字段。复用项用 `reused_from` 指向原项目。试飞记录使用 `requestId`、`port` 和 `drafts`。内部草稿字段统一使用下划线命名。
- **下载任务记录**。仅本机可访问 `GET /api/drafts?limit=100` 或 `GET /api/drafts.csv?limit=100`。省略数量时最多返回 500 条，按最新观测顺序排列。JSON 包含版本 `schema_version`、来源 `source`、状态 `status`、截取前总数 `total` 和任务数组 `tasks`。CSV 中 `_ratio` 后缀表示 0～1 的比率。回放时只导出选中帧的任务，不读取本机实时数据。这里的请求标识用于区分运行器日志中的观测记录，作用域与 HTTP 请求 ID 不同。

## 判断统计能否归属到当前请求

| 来源 | 证据 | 无法确认的情形 |
| --- | --- | --- |
| `response` | 原生 llama-server 为该次请求返回 `timings.draft_n` 和 `timings.draft_n_accepted` | 缺少计数、字段不全或计数矛盾。部分版本无候选时会省略这两个字段。 |
| `task_log` | 带任务编号的日志提供采纳数与提出数 | 端口、槽位、任务或生命周期冲突。多个运行器共享日志时，无标记消息无法区分来源。 |
| `metrics_delta` | 同一个独立进程在单次请求前后的空闲快照差值，可确认零候选、验证步数和各位置的采纳数 | 进程重启、计数器重置、请求重叠、槽位繁忙、输出计数不匹配或缺少序列。 |
| `statistics_delta` | 相邻两次投机解码器累计报告只增加一次开始调用，可求出尝试次数、序列数量和实现内部耗时 | 缺少前值、多次开始调用、实现变更、计数重置或归属不明。 |

`source` 用 `+` 连接相互印证的来源。可信度是证据类型。`direct` 表示请求或任务直接报告，`exclusive` 表示在独占条件下求差，`correlated` 表示本机 HTTP 请求与日志区间匹配。共享日志必须包含单个任务的开始和释放事件，生成数量完全匹配，且没有已知重叠。即使其中一个请求被取消，进程内交叉的日志区间也不能独立归属。外部客户端可能无法全部识别，研究实验宜使用独立运行器。

原生并发请求必须能从响应识别唯一槽位。空闲槽位报告的任务 ID、该槽位在日志区间内唯一的完整任务及其输出计数必须一致。不能按返回顺序猜测归属。响应自带的可信计数仍可单独采用。进程累计量不分摊给并发请求。

| 状态 | 解读 |
| --- | --- |
| `measured`，提出数大于零 | 接受率为采纳数除以提出数。拒绝率为拒绝数除以提出数。全部拒绝时接受率为 0%。 |
| `measured`，提出数为零 | 确认没有候选。两个比率均无定义。解释零值前先检查后端是否开启投机解码。 |
| `unavailable` | 证据不足，计数未知。 |
| `ambiguous` | 数据矛盾、请求重叠、计数重置或标识复用。 |
| `invalid`、`truncated`、`cancelled` | 数据无效、采集不完整或请求已取消。不得按实测零值参与汇总。 |

## 看清分母

JSON 比率以 0～1 表示。命令行 CSV 中以 `_pct` 结尾的字段用百分数表示。一次草稿尝试可以没有序列，一个被采纳的序列可能只贡献前缀。验证步指目标模型完成的一轮候选验证。`accept_ms` 只记录投机解码器处理采纳结果的时间。目标模型的验证耗时需要单独计时。

- `mean_accepted_length` 为已采纳 token 数除以实测验证步数。运行器打印的均值可能额外计入一个目标模型 token。座舱不会用四舍五入后的均值反推验证步数。
- `accepted_by_position[i]` 是采纳到第 i+1 个位置的验证步数。除以全部验证步数可得到前缀保留比例。要计算该位置有候选时的条件接受率，还需要到达该处的候选序列数，只有经过总量校验的完整 `steps` 轨迹才能提供分母。
- 令 C₀ 为总验证步数，Cₖ 为至少采纳 k 个 token 的步数。恰好采纳 k 个的步数为 Cₖ − Cₖ₊₁。由此能还原含零长度的 `accepted_length_histogram`。仅凭这些数值无法还原提出长度分布。
- `contribution` 为采纳数除以实际返回的输出 token ID 数量，包括确实返回的 EOS。对原生响应，座舱要求流式 ID 数与两处输出计数一致，正常结束，没有停止字符串或上下文截断，上下文容量足够，且最终缓存数等于输入数加返回数减一。最后一项用于识别在预先验证的候选块中途停止的情形。普通 Ollama 响应缺少这些证据时显示 N/A。

上游实现可能变化。请核对安装版本。[脱敏 Windows 样本](../tests/fixtures/ollama-0.40.21-drafts.json)来自 Ollama 0.40.21 及其捆绑的 llama-server，仅保留计数和计时等证据，已移除提示词、回答、token ID 和模型路径。用 `cargo test --locked --test drafts` 回放样本，用 `cargo test --locked --test request` 验证传输和导出。

## 保存范围与监控

独立启动的引擎每五秒检查一次自己的临时日志，达到 64 MiB 时截断。只有解析进度追上完整日志且同一进程与端口持续唯一时才延续加载信息。旧任务与草稿计数全部清空，从新提示词开始统计。进度落后、身份不明或外部轮转时需重新取得启动证据。用户指定的日志不会被截断。

解析器最多保留 500 个任务。快照中每个运行器最多附带 12 个近期任务。`ollama_hud_recent_draft_` 前缀的 Prometheus 仪表值仅统计当前运行器窗口中已完成且未取消的任务。先比较 `measured_requests` 和 `requests` 判断覆盖范围。`acceptance_ratio` 为采纳总数除以提出总数，分母为零时省略。指标不带逐请求标签。

试飞历史保留最新 500 条。日志过大时，座舱在写锁保护下压缩 JSONL 并原子替换。首次压缩旧版或损坏的历史时，若同名文件不存在，会保存独立的 `flights.jsonl.before-hud-0.5.bak`。清空当前历史后该备份仍保留，分享或删除本地数据时应单独检查。草稿遥测只保存计数和计时等元数据。批量推理输出仍包含用户请求的回答，后端诊断日志也可能含有隐私内容。

`serve` 使用 `--data-dir` 指定存储目录。`launch` 指定 `--lab-dir` 后，实验和试飞摘要会在引擎重启后保留。省略时独立引擎只临时保存试飞历史，实验仍保存在默认目录。桌面版的独立引擎和连接模式共享本地记录。
