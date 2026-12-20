# Research Lab measurement handbook

[简体中文](#研究实验室指标手册) · [English README](../README.md) · [中文说明](../README.zh-CN.md)

Research Lab stores the measurements and the settings used to collect them together. The unit of analysis for a speculative decoding experiment is a pair of requests. A single request can report draft counts even when no speedup can be measured. Start with **Speculation Analytics**, select a point, then inspect both request IDs, their settings, actual cache counts, output checks and raw draft evidence.

## Reproduce a study

1. Export its JSON configuration and keep the complete experiment JSON. CSV is suitable for tabular analysis. The JSON retains nested timing, sensor, draft and validation evidence.
2. Check the model digest, quantization, hardware fingerprint, OS, backend, HUD version and prompt template. Use the same token limit, seed, temperature, context, parallel width, cache policy and warmup count. Keep background load comparable.
3. Run `ollama-hud lab --config experiment.json` with the exported configuration. A new run starts a new series. Inspect the effective settings and any excluded pairs before drawing a conclusion.
4. Compare matching tasks within each model. For comparisons across tokenizers, examine characters/s, bytes/s, elapsed time and the number of tasks that passed a verifiable check. A shortened or incorrect response may finish early.

For an independent arithmetic check, run `python tests/audit_lab.py experiment-results.json --min-pairs 1` on a full A/B export. The script uses only the Python standard library. It reconciles IDs, prompt digests, arm settings, raw timings, energy channels, attributable draft counters, available step totals, grouped statistics and median bounds. Add `--min-per-group 5` to require five complete paired rounds for each requested model, workload and context. Add `--with-csv` to check a sibling Rust CSV export with the same base name. Omit both minimums for a study without A/B pairs.

The built-in tasks are synthetic. The Lab can retain output hashes and validation details without the generated text. The opt-in output setting includes model replies. Review exports before sharing. An import cannot establish that someone else's measurements are authentic.

## Timing and denominators

| Field | Definition |
| --- | --- |
| `wall_ms` | Monotonic client time from dispatch to the terminal streaming event. Excludes warmup, sensor readout after completion and output evaluation. |
| `ttft_ms` | Dispatch to first nonempty streamed text. Network framing and buffering are included. |
| `load_ms` | Model preload or direct server startup, outside the measured request. Group statistics deduplicate repeated load IDs. |
| `request_load_ms` | Load duration reported within an Ollama request. |
| `prefill_tps` | 1,000 × processed prompt tokens / prefill milliseconds. Reused tokens are excluded when the backend reports them. |
| `decode_tps` | 1,000 × decoded tokens / decode milliseconds, using backend timing. |
| `batch_tps` | Sum of generated tokens across all lanes / batch wall seconds. Each completed batch counts once. |
| `chars_per_s`, `bytes_per_s` | Visible Unicode scalar count or UTF-8 byte count / request wall seconds. |
| `completed_per_s` | Tasks / batch wall seconds on complete batches where every output passed a task check. Inspect failures alongside this conditional rate. |

Server phase durations can overlap client intervals. Summing preload, prefill, TTFT, decode and streaming would double-count time. A reported duration without endpoints establishes its length only. Local queue time describes the wait for HUD dispatch. Backend queue time needs its own timestamps.

Configured context, evaluated input, cached prefix, observed slot occupancy and allocated KV buffers use distinct fields. A slot token count need not equal prompt + output tokens. For example, the last sampled token can be returned before it enters the cache. `remaining_tokens` is arithmetic headroom using the configured limit and measured demand, where available and without a reported shift. It does not guarantee that generation will continue. `kv_mib` reports allocation. Occupied bytes require separate instrumentation. The optional dense F16 estimate uses layers × KV heads × (key width + value width) × 2 bytes × context × slots only for recognized architectures with explicit dimensions. Hybrid or variable layouts can lack a valid estimate.

## Attribution and A/B arithmetic

The direct endpoint can supply a final slot ID per request. In an overlapping batch a lane needs a unique observed slot and a fresh task on that slot. Submission order alone is never an identity. For a private, exclusively observed batch the Lab can also prove **zero** proposals across all lanes. This requires successful requests, distinct fresh jobs, an idle runner at both boundaries, matching total output, previously exercised proposal and verification counters, no counter reset, and unchanged proposal, acceptance and verification totals. All proposal counts are nonnegative. A sum of zero therefore entails zero for each lane. The `draft_evidence.batch_zero` record preserves the boundaries. Positive counter changes are never apportioned by lane count. Old observations without the evidence stay unknown.

For the 9B checkpoint investigation, compare the [selected task and cumulative counters](../tests/fixtures/ollama-0.40.21-ornith.json) with the typed, per-source entries in newer exports. A checkpoint replay line can follow an initially rejected prefix. Summing these trace lines as if they were independent drafts can double-count work. A conflict keeps the readings available for diagnosis but suppresses the final acceptance and contribution.

A pair needs exactly one successful, verified OFF request and one successful, verified N-gram ON request under one pair ID. The engine checks identity, digest, prompt hash, template, sampling, model, context, quantization, parallelism, settings and positive durations. It rejects duplicate IDs, conflicting cache measurements, incompatible recorded runner controls, cancellations and incomplete pairs. Unknown cache counts are flagged. An unambiguously timed pair can still lack attributable draft statistics. Only pairs with a measured positive proposal count enter the acceptance scatter plot.

Each worker start receives a `segment_id`. A pair crossing a pause or restart is marked `interrupted`. Complete pairs on either side can still contribute to the same controlled comparison. Holdout validation omits both arms of each split round and withholds a tuning recommendation. A restarted sustained test retains its individual observations and percentiles, while cross-restart decay, growth and leak estimates stay unavailable. Older records without IDs share an implicit segment unless different load IDs or runner ports reveal a restart in the sustained series.

Let A and B be matched OFF and ON wall times, P proposed draft tokens, K accepted draft tokens, N final output tokens and V reported verification steps.

| Quantity | Formula and interpretation |
| --- | --- |
| Acceptance | 100 K / P. P = 0 gives N/A. K = 0 with P > 0 gives a measured 0%. |
| Rejection | 100 (P − K) / P. Requires P > 0. |
| Contribution | 100 K / N only when the backend can establish that accepted tokens entered the final output. |
| Accepted per verification | K / V. Draft attempts, generated sequences, accepted sequences, verification steps and final tokens have different meanings. |
| Accepted tokens/s | 1,000 K / B with B in ms. |
| Wall speedup | A / B. Values over 1× mean the ON request finished sooner. |
| Decode speedup | ON decode tok/s / OFF decode tok/s. |
| Saved time and latency reduction | A − B and 100 (A − B) / A. A negative result indicates lost time. |
| TTFT change | ON TTFT − OFF TTFT. Relative change divides by OFF TTFT. |
| Energy saving | 100 (OFF joules − ON joules) / OFF joules for the same sensor scope. |

Cumulative counters require an exclusive, consistent before/after interval. A reset, conflicting counts or ambiguous lane ownership cannot establish a per-request value. Confirmed zero proposals on the ON arm are counted separately. Zero counters from an inactive OFF implementation do not count as failed drafting. Data missing from the backend remain unavailable. Per-position accepted counts alone cannot establish how many proposals reached each position. A position-specific acceptance rate requires that denominator.

## Statistical interpretation

- Each group holds the digest, workload, prompt, context, output cap, seed, sampling, parallel width and other controls fixed. The paired speedup median is median(Aᵢ / Bᵢ). The ratio of arm medians is median(Aᵢ) / median(Bᵢ). They can differ.
- `order_ab` and `order_ba` summarize the speedup ratios separately when OFF ran first and ON ran first. `order_ratio` divides the first median by the second. With at least two serial pairs per order, a median above 1.03× in one order and below 1/1.03× in the other raises `order_conflict`. A conflict withholds a positive recommendation. This is a sensitivity check, without attributing the cause to order, warmup, load or temperature.
- Weighted acceptance is 100 ΣK / ΣP over attributable rows. The request mean gives equal weight to each defined K / P. Empty samples and undefined denominators give N/A. The standard deviation uses n − 1. Percentiles linearly interpolate at rank (n − 1) p.
- A bounded 95% median interval needs at least six independent, identically distributed observations. Sort the sample and take the outermost inward rank k with Pr[Binomial(n, 0.5) ≤ k] ≤ 0.025, counting from zero. Report [xₖ, xₙ₋₁₋ₖ]. Six observations give the full range. Five give descriptive statistics only. The Lab suppresses these intervals for dependent lanes and continuous stress series. Thermal drift and correlated runs can still invalidate the independence assumption.
- Five matched serial pairs are the minimum for a directional performance label. A median ratio above 1.03 and a lower bound above 1× indicates a measured benefit. A median below 1/1.03 and an upper bound below 1× indicates a slowdown. With five pairs the bounds are the observed minimum and maximum. The approximately 3% practical margin is a screening convention. It is independent of draft acceptance.
- An empirical break-even bracket needs one well-supported transition from slower to faster within one controlled group. Each occupied ten-percentage-point band must have a median interval entirely on one side of 1×. The bracket uses the largest observed acceptance in the final slow band and the smallest in the first fast band. Sparse, mixed or non-monotone evidence gives N/A. The bracket does not predict other models, prompts or machines.
- In a temporary combined view, compatible serial comparison and A/B rows can share a group. Each sustained or tuning source keeps its original mode and experiment ID. Its rows stay separate from other studies and do not receive an independent-sample confidence interval. A worker restart does not turn consecutive stress requests into independent trials.
- A resource Pareto point maximizes median visible characters/s and minimizes median wall time and peak sampled runner working set for matched tasks. A competitor must be at least as good on all three axes and strictly better on one to dominate a point. This comparison says nothing about semantic correctness.

## Recommendation and tuning

Only a completed source study with its scheduled rows can contribute to a combined analysis or yield actionable advice. An import needs the original completion state. A failed request in an otherwise finished run remains part of the schedule. A group with an excluded pair (`excluded_n`), missing attribution or incomplete controls retains descriptive timing only. A failure in one workload does not invalidate an unrelated, fully observed workload.

The advisor uses earlier results for the same workload and settings. It withholds a positive recommendation for unequal lengths, failed or unresolved output checks, concurrent lanes or observed available memory below 1 GiB. The policy comparison is a replay of held-out pairs. For each exact task it learns from the first three serial pairs and evaluates subsequent pairs. It chooses ON only when all three were faster, had comparable checked outputs, showed no low-memory warning and the median ratio exceeded 1.03. The reference policies use those same held-out requests. Each model and context starts warm. A change in draft policy adds the measured incoming preload as a **reload estimate**. If unavailable the adjusted total stays blank. Service teardown and simultaneous background activity can change the actual cost. The advisor makes no automatic changes.

The tuner keeps the supplied configuration as profile 0. It searches a bounded grid of nearby settings, with prerequisites such as Flash Attention for quantized KV and direct-server support for custom N-gram controls. It respects model limits, avoids automatic CPU-only placement, and avoids widening large-model concurrency. Keep-alive stays fixed. A continuously warm experiment cannot verify a benefit from a different idle timeout.

The warm-cache profile explicitly primes the same prompt. The recommendation only applies when that prefix is available for reuse. The trial reports preparation time separately in `cache_prepare_ms`. The timed request excludes that setup cost. Cache-policy candidates must actually change the observed reuse count in the intended direction. A different request that leaves the same effective runner setting in place cannot establish an improvement from that setting.

| Objective | Measured selection rule |
| --- | --- |
| Maximum throughput | Maximize median complete-batch tok/s. |
| Minimum latency | Minimize median request wall time in ms. |
| Fastest first token | Minimize median first-text time in ms. |
| Minimum memory | Minimize median batch peak runner working set in MiB. Separate device memory is reported independently. |
| Maximum energy efficiency | Maximize serial tokens/J with matching measured sensor coverage. |
| Balanced performance | Maximize batch tok/s while keeping median latency, TTFT and peak runner working set each within 5% of the corresponding default median. |

Each profile needs two complete search batches. Lane latencies are reduced to a batch median before taking a median over rounds. A failed request, missing verification, changed task, failed output check, resource warning or missing required metric disqualifies the profile. The strongest eligible alternative is remeasured against the original configuration on at least three independent holdout rounds. Ratios are oriented so larger is better. Confirmation requires a median >1.03×, lower bound >1×, at least 80% of rounds improved and the candidate's held-out median beats the baseline. Below six rounds the lower bound is the observed minimum. These are conservative operational criteria, without a claim of a global optimum. Exporting a verified configuration creates a repeatable comparison run. Use the original configuration to restore the initial settings.

## Output checks

### Interpreting the edit sweep

An observed change of direction between adjacent **requested edit fractions** is distinct from a threshold for **draft acceptance**. The optional `summary.edit_transition` is scoped to a complete single-run set of eight plain-text fixtures, one verified configuration, serial requests, at least six pairs per fraction and the same decoded length. Each output and prompt must match the corresponding built-in hash. The adjacent endpoints must also share input length and show opposite effects with the median intervals wholly on opposite sides of 1×. A gap, ambiguous ordering or reversal prevents the annotation. The shaded range in Draft analysis does not interpolate an exact crossing. Other prompt families can behave differently.

The text validator also reports `line_ends_match` for new records. It ignores only ASCII spaces and tabs at line ends. Indentation, line count and LF versus CRLF remain significant. The exact-match result, character errors and edit distance always apply to the original text, including whitespace. The plain-text controls keep the same reference and add an explicit formatting instruction. The code validator identifies a bare return statement as a missing function definition and records zero executed cases. The `strict_code` companion asks explicitly for the signature without revealing the expression. Prior observations retain the original verdict.

For the controlled 20-line tasks, compare `mutate_5` with `plain_5`, for example. When the item IDs align, the checker counts correct requested values separately from exact changes on other rows. A content match with only extra line padding uses the distance from the reference for `unexpected_edits`. Earlier minimum-edit scripts could align part of a new word with the added spaces and miss an otherwise correct value. The UI flags that conflict on older records. The CSV and JSON preserve the original fields. The archive audit checks the expected text with and without two spaces at each LF against the recorded output hashes.

Use the input sweep to hold the requested operation fixed while varying the number of unrelated synthetic rows. The task stores a row count, measured prompt token count, actual reused prefix, observed slot limit and output checks separately. A changing prefill share can alter the wall-time benefit even with a similar decode ratio. The context page omits unverified groups from its plots and retains their settings for inspection in the table.

- Copy and edit fixtures compare full Unicode scalar sequences, preserving whitespace. Character error rate is 100 × Levenshtein distance / reference length. Insertions can raise it above 100%. An empty reference has no rate. The local-edit checker compares minimum edit scripts against the source. Equivalent alignments of repeated text can produce different operation counts. Distance computation is bounded to 16,384 scalars and two million residual matrix cells. Exact equality remains available above those limits.
- A token-limited prefix can agree across both arms and still fail a complete copy. The controlled mutation percentage refers to designated input rows. It does not specify measured acceptance.
- JSON requires a parseable object with unique keys. The bundled closed schema checks field sets, nested shapes, array lengths and numeric types against the expected object. It checks the target field and unaffected fields separately. Object member order can change.
- The code fixture checks a two-line Python `adjust(x)` function. A small non-I/O parser accepts decimal integers, `x`, parentheses and unary or binary +, − and multiplication. It bounds input length and nesting, uses checked integer arithmetic and evaluates eight fixed cases. Passing also requires multiplication with one use of the input in the expression. Unsupported Python remains unassessed. No interpreter executes model text. Finite tests cannot prove arbitrary program equivalence.
- Open writing, translation and summaries report lengths, specified constraints and repeated four-character windows. The 300-word fixture counts whitespace-separated units containing at least one letter or number. Required English words are matched case-insensitively at word boundaries. Numerical readings are checked separately from longer decimals or negated values. Optional reference similarity is 100 × (1 − distance / longer length). Literal similarity and byte-identical output hashes measure consistency. They do not assess truth, completeness or translation quality. Within-arm repeatability is the fraction of unordered successful hash pairs that match.

## Resources and regression

On a confirmed active NVIDIA board the Energy view also shows the sampled SM clock and first-text latency. The time plot uses the retained in-request samples. A first-text point requires a nonnegative clock reading strictly before the first visible text. The sampler floors offsets to milliseconds, so the whole sampled millisecond must end by the first-text boundary. Fast answers can be underrepresented. A clock change can reflect idle time, other work, power policy or temperature. There is no clock-based throttling verdict.

Manual regression results identify the compared baseline and candidate by local ID. For an import, the source ID points to its original experiment. The metric rows distinguish each side's model, context and drafting arm. The dedicated JSON and CSV exports contain the complete comparison even when the table is paginated. After editing the threshold or selection, run **Compare** again. An unchanged displayed result retains its previous source IDs.

GPU board readings come from the monitored NVIDIA device via `nvidia-smi` when available. GPU energy uses trapezoidal integration at the request boundaries and requires evidence of weight placement on the single monitored NVIDIA board. A readable Linux powercap package counter can supply CPU package energy by interpolating the cumulative joules counter at each boundary and taking the difference. Incomplete readings, counter resets, gaps, concurrent attribution and mixed sensor scopes can suppress energy results. Estimated joules include idle draw and other work on those devices. The scope excludes unmonitored components. Report joules/token as J / N, tokens/J as N / J and joules per 1,000 output tokens as 1,000 J / N. The experiment total needs consistent coverage for every successful request.

Diagnostics give the source scope and a falsifiable check. High CPU or GPU utilization is a clue. Low token rate cannot establish bandwidth saturation. Temperature alone cannot confirm throttling. Sustained tests compare medians in the first and last windows, each max(3, floor(n/4)) successful requests with no overlap. Decay is 100 × (first − last) / first. A potential memory-growth flag needs at least twelve complete samples, rising window medians and growth over both 128 MiB and 10%. Allocator retention can produce the same pattern.

Regression checks require the same hardware fingerprint and compatible tasks, template, sampling and backend mode. The report allows one controlled factor change and compares each matched stratum separately. It uses marginal median intervals for durations, rates and memory. Error-rate and repeatability comparisons use Wilson intervals, with adjacent disjoint output-hash pairs for repeatability. Rate changes use percentage points. Other changes are relative to the baseline. A regression alert requires the entire range formed by the two marginal bounds to exceed the configured practical threshold in the harmful direction. This range is a screening rule, without a joint or multiple-comparison confidence guarantee. Sparse or conflicting evidence stays inconclusive.

An aligned but unfinished, interrupted, failed or partially measured experiment can show descriptive changes only. The report returns `descriptive_only: true` and suppresses interval-based verdicts in either direction. An import needs the original completed status, measured data quality and complete recomputed coverage for alerts. A legacy timing-only import cannot establish these conditions. Regression acceptance is the median of defined per-request rates. Repeatability uses disjoint pairs to avoid counting the same output multiple times. Error rates use completed attempts and errors, with cancellations reported separately.

Runner memory is a sampled process working set. The host loop targets 220 ms between checks and an independent process sampler targets 55 ms. Windows reads the current [working set](https://learn.microsoft.com/en-us/windows/win32/api/psapi/ns-psapi-process_memory_counters) through [GetProcessMemoryInfo](https://learn.microsoft.com/en-us/windows/win32/api/psapi/nf-psapi-getprocessmemoryinfo) using a handle held for that runner. `runner_samples` counts readings in the actual request interval before display decimation. No reading in that interval means no peak. Memory between samples can be higher. Switching the monitored process discards its sample buffer. An explicit working-set budget requires a valid initial sample and stops the study after two seconds without a valid reading. Older captures used only the host tick, so some fast requests have no memory result. The tuner discards a configuration if its objective needs missing measurements.

## 研究实验室指标手册

**并发与冲突**。直连请求需要唯一槽位、新任务以及完整的开始与结束证据。一个独占批次若全部请求成功、两端均空闲、输出增量吻合、先前确实有过提案和验证、且此次提案数、采纳数和验证次数都没有增加，才可以从非负性判定每个请求均为零候选。整批正增量绝不按槽位均分。检查点恢复日志可能描述同一验证步骤的新一次执行，不能直接把两行相加。来源冲突时，独立读数留作排查，采纳率和贡献率保持不可用。

**输入与格式**。输入长度实验只增加无关的合成仪表记录，保持同一 JSON 编辑目标，并分别测量输入 token、实际命中的前缀、槽位上限与输出。文本校验新增 `line_ends_match`，只在这一项里忽略行尾的半角空格和制表符。缩进、换行数量、LF 与 CRLF 的区别仍保留，原始编辑距离和严格通过标准不变。代码如果只返回一条 return 语句且缺少所需的函数定义，记为格式失败，执行用例数为零。

### 如何复测

导出完整实验 JSON 和配置，将配置文件命名为 `experiment.json` 后运行 `ollama-hud lab --config experiment.json`。核对模型摘要、量化、硬件、系统与后端版本、提示词模板、采样条件、并发、预热和缓存状态。原始 JSON 保留嵌套证据，CSV 适合表格分析。实验采用合成任务，默认保存输出摘要与校验信息。启用原文保存后，分享文件前请先检查内容。

使用 `python tests/audit_lab.py experiment-results.json --min-pairs 1` 独立复核完整 A/B 实验导出文件中的配对、摘要、计数、耗时、能耗与统计区间。添加 `--min-per-group 5` 可要求每个模型、任务及上下文组合至少有五轮完整配对，添加 `--with-csv` 可同时核对同名的 Rust CSV 导出。该脚本只使用 Python 标准库。

### 投机解码与统计

- 「草稿分析」中的指定修改比例变化区间仅用于八档纯文本原题。要求同一运行段、同一模型配置、等长串行输出、所有提示词与答案摘要匹配，每档至少六对。只有相邻两档实际输入长度也相同，且获益和减速的区间分处 1× 两侧、没有反复转向时，才标示这两档。这个范围的横轴是用户要求改动的行数比例。区间内的具体交点和草稿采纳率阈值都未知。

- A 表示关闭，B 表示开启。每组必须有独立请求 ID、相同配对 ID、可验证的运行器设置、相同模型和提示词。采样、缓存计数或 GPU 分配出现已知冲突时排除该对。归属不明的草稿不会进入散点图，独立可信的耗时仍可保留。
- 每次工作进程启动会产生一个 `segment_id`。跨暂停或重启的配对标为中断，前后独立完成的配对仍可汇总。调优复测遇到跨段配对时同时排除两组对应轮次，暂不推荐配置。持续测试重启后保留原始读数和分位数，暂停跨段衰减、内存增长和疑似泄漏判断。
- 只有原实验已完成且计划记录齐全时才可临时合并或给出配置建议。单个任务存在排除配对、归属冲突或控制项不完整时仍保留计时，但暂停该任务的建议。持续测试和调优各自保留源实验编号与原始类型，分别报告描述性结果，避免把相关样本当成独立重复。
- 令 P 为提出数、K 为采纳数、N 为最终输出量、V 为真实验证轮数。采纳率为 100 K / P，拒绝率为 100 (P − K) / P。只有确认采纳词元进入最终输出时，才能报告贡献率 100 K / N。每次验证平均采纳 K / V 个词元。P 为零时采纳率无定义。P 大于零、K 为零时才是 0%。缺失日志不能记为零。
- 耗时加速比为 A 耗时 / B 耗时，解码吞吐比为 B 速度 / A 速度。节省时间为 A − B，延迟降幅为 100 (A − B) / A。首词元变化为 B − A。预加载独立计时，客户端流式响应与服务器阶段可能重叠。
- 加权采纳率使用总采纳数 / 总提出数，逐请求均值只统计有定义的请求。逐对加速比的中位数与两组耗时中位数之比独立计算。标准差采用 n − 1，分位数线性插值。至少六个独立同分布样本才给出有限的非参数中位数 95% 区间。并发槽位和持续测试不视作独立重复。
- AB 为先关后开，BA 为先开后关。分别计算这两种顺序下逐对加速比的中位数，再以 AB 中位数除以 BA 中位数。每种顺序至少两组串行配对，且一组中位数高于 1.03×、另一组低于 1/1.03× 时标记顺序冲突，暂停正向推荐。该检查仅提示结果对顺序敏感，不能单独确定原因。
- 至少五组等长串行配对，且中位加速比超过 1.03×、下界超过 1×，才标为实测加速。五组时下界使用样本最小值。未通过输出检查、工作量不等或内存余量过低时不建议直接启用。盈亏平衡区间仅在同组多个采纳率区间均有充分样本且出现一次明确转折时提供。不同任务之间不能套用同一阈值。

### 质量、调优与资源

- 确认显卡归属后，能耗页还会绘制请求中的 GPU SM 频率与首段延迟。读数偏移按毫秒向下取整，只有该毫秒完全处于首段输出之前才会进入早期采样图。快速回答更容易缺少早期读数。整卡频率同时受到空闲状态、其他工作、功耗策略和温度的影响。

- 手动回归对比会列出实际采用的基准、候选及两组的开关方向。专用 JSON 和 CSV 保留本机编号、原实验编号、阈值、全部指标、样本数与区间。修改条件后请重新对比。上一次的结果与导出保持原来的来源和方向。

- 运行器内存以请求窗口内采到的进程驻留集为准。主机巡检约每 220 毫秒一次，进程内存独立按约 55 毫秒采样，切换进程时清空旧读数。`runner_samples` 是请求内压缩前的采样次数。瞬时峰值可能更高。显式启用工作集上限时，需要先成功读取进程内存。确认后连续两秒无法读取会停止实验。早期实验只在主机巡检时采样，部分短请求没有内存读数，依赖该读数的调优不能据此推荐配置。
- 受控修改的原题和纯文本组使用同一份 20 行记录和答案。行号匹配时，单列指定行中正确的值和其余行发生过的任何变化。仅行尾空白不同时，新增的多余字符按相对参考答案的编辑距离计数。早期编辑路径可能将新增空格与修改的单词错误对齐，界面会提示冲突，原始记录仍可下载核对。

- 复制与修改按完整文本计算编辑距离及字符错误率。达到生成上限的前缀可能逐字一致，同时无法完成任务。JSON 检查重复键、字段结构、目标字段与其他字段。代码在无外部访问的受限算术解析器中进行静态检查和八个固定用例测试，不执行任意模型代码。开放写作与翻译只校验可观察约束。300 词任务按空白切分，仅统计含字母或数字的片段。相似度不能判定语义正确性。
- 自动调优以原配置为基准，每个候选先测两轮，再对候选与基准独立配对复测至少三轮。吞吐量看整批 tok/s，延迟与首词元看毫秒，内存看运行器峰值工作集，能效看同一传感器范围的串行 tok/J。平衡目标在延迟、首词元和峰值工作集的中位数各自增幅不超过 5% 时最大化吞吐。必须至少 80% 复测改善、中位改善倍数超过 1.03× 且下界大于 1×。原配置不会被永久更改。
- 热缓存配置只有在同一提示词已预填充、实测复用量增加时才可推荐。被测请求耗时不含预填充操作本身，准备时间单列为 `cache_prepare_ms`。首次请求应另行考虑该开销。
- 自适应建议以前三组历史数据决定后续留出样本的策略。每次切换使用进入目标配置时的预加载耗时估算重载成本。测不到时不补零。保持驻留时间在连续预热实验中固定，无法据此判断空闲后重载的收益。
- 上下文上限、输入长度、槽位词元量、KV 分配与实际占用分别记录。对能确认权重分配的单块 NVIDIA 板卡，按功率曲线做梯形积分。Linux 的 CPU 封装能耗来自可读的 powercap 累积焦耳计数器，并在请求边界插值后作差。两者都包含空闲与其他进程的影响，不能当作整机能耗。跨模型请同时查看字符速度、字节速度、任务耗时和正确性。
- 持续测试比较首尾窗口的速度、工作集与交换空间。增长提示需要至少十二条完整样本、多个窗口中位数持续增加且增量同时超过 128 MiB 和 10%，仍需排除分配器缓存。回归判断要求硬件相同、工作负载可比且至多改变一个因素。比例类指标比较百分点，其他指标使用相对变化。区间不足或重叠时保留不确定性。
- 对齐条件但未完成、已中断、失败或测量不完整的实验只提供描述性差异，不判定回归或改善。导入档案用于告警还需原始状态为已完成、原始数据质量为实测且本地重新核对的覆盖完整。回归采纳率采用有定义的逐请求采纳率中位数，重复性采用互不重叠的输出配对。错误率的分母为成功和失败尝试之和，取消请求单独记录。
