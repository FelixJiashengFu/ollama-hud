# Batch planner · 批次规划

**Should I pay for a runner change to process the next N requests?** Open a completed N-gram A/B study in your **local** Research Lab, select **Advisor → Batch planner**, enter the number of consecutive requests of the same kind and press **Calculate**. The local `#planner` link opens this view. It prefers a completed local study and falls back to the embedded M2 example. [Browser replay](https://felixjiashengfu.github.io/ollama-hud/#planner) and the offline desktop read three recorded plans. Only a local live HUD or the CLI recomputes arbitrary volumes and deadlines.

**这批任务值得切换吗？** 在本机座舱按 **Alt+L → 投机建议 → 批次规划**，输入同类任务的连续请求数。选「关闭组已预热」表示继续关闭无需重新启动。选「两组均冷启动」表示两种方案都要先启动和预热。首字和总耗时上限均可留空，单位为毫秒。计算基于完整实验，页面筛选不会删掉失败样本。

| 结果 | 如何使用 |
| --- | --- |
| 建议开启 | 预热请求逐条通过任务校验和填写的时限，按本次最小单条节省与最大额外准备成本组合估算也有正收益。 |
| 建议关闭 | 关闭方案达标，切换未显示足够收益，或开启方案超时。 |
| 需要复测 | 查看本行的具体原因。证据有缺口、两组都未达标、或中位估计与保守估计分歧时，不自动选边。 |

点击 **详情与复测** 可下载单任务配置。如果本机模型标签和摘要匹配且后端支持，还可以带入「新建实验」审核。只有明确开始实验才会进入现有队列。打开页面、计算和下载均不会更改 Ollama 服务。结果只适用于本次机器、模型摘要、后端、上下文和测试提示词，无法保证其他输入的表现。

## Reproduce without a model

Run from this checkout with a newly built CLI. The following commands only read local files and create new exports.

```sh
cargo build --locked --release
HUD=./target/release/ollama-hud
STUDY=docs/benchmarks/rtx2080-ab.json
"$HUD" lab --plan "$STUDY" --requests 250 --ttft-ms 150 --wall-ms 600 --output plan.json
"$HUD" lab --plan "$STUDY" --start cold --requests 100
"$HUD" lab --plan "$STUDY" --retest json --output json-retest.json
```

To run a fresh measurement on a machine with the matching model, review the exported configuration and run `ollama-hud lab --config json-retest.json --output fresh.json`. Then run `ollama-hud lab --plan fresh.json --requests 250`. Each retest uses the built-in task, one tag, one context, one lane, an unprimed prompt, at least two warmups per arm and at least six rounds rounded up to an even count. It omits notes and responses. A capped output doubles the generation budget up to the lower of 1,024 and context minus one. If it cannot increase, no automatic configuration is offered. A fresh study can still fail. Open-ended tasks need a substantive check before a setting can be recommended. The CLI resolves the exact tag against the local catalog at run time. Check the digest on a different installation.

The loopback-only endpoint `POST /api/lab/plan` accepts exactly one local `id` or embedded `example` (`m2`, `ab`, `input`, `format`, `edits`, `rejected`). It shares the Lab's origin and I/O limits. It accepts no executable, path, URL, prompt or study upload. Use the existing import action for a saved v1 study.

```json
{"example":"ab","requests":250,"start":"off","ttft_ms":150,"wall_ms":600}
```

The default is 100 requests per task with OFF already warm and no latency limits. Counts range from 1 to 1,000,000. Each optional limit must be positive and at most 86,400,000 ms. Totals are for each independent group. **Do not add net savings across groups** since several tasks may share the same load cycle. A passing count requires a successful verified task check and every requested warm limit. Errors count as failures. Unknown outcomes stay visible in the total and separately as `unknown`. These are observed counts, without a population percentile guarantee.

## Evidence and arithmetic

The engine reconstructs matches from raw records, ignoring imported summaries. It checks actual arm order, uniqueness, model identity, built-in prompt hash, runner configuration, cache evidence, measured draft counts, trial completeness, output quality, resource warnings and the [advisor's existing gain and order checks](../src/lab/analysis/advisor.rs). It declines to extrapolate parallel, segmented or explicitly primed measurements. The cache range shows actual token reuse, which can vary even without explicit priming. A new parser cannot authenticate an external recording or reconstruct missing output text.

For each eligible matched pair let **d** be the OFF wall time minus the ON wall time. Compute **S** for each load cycle as measured process startup plus the sum of all warmup wall times. The [session implementation](../src/lab/runtime.rs) includes native model loading in startup and Ollama loading in its first warmup. The displayed preload therefore contributes **once**. Missing required timing stays unavailable.

| Starting state | Extra setup C | Conservative extra setup H |
| --- | --- | --- |
| OFF already warm | median S(ON) | max S(ON) |
| Both cold | median S(ON) − median S(OFF) | max S(ON) − min S(OFF) |

For N consecutive requests, estimated net savings are **N × median(d) − C**. With positive per-request savings the first strictly profitable batch is **floor(max(C, 0) / median(d)) + 1**. The conservative threshold uses **H** and **min(d)**. A nonpositive marginal saving has no sustained break-even point. An ON decision requires the original advisor to recommend drafting and both estimates to pass. The conservative figure combines observed extremes. It is a sensitivity check, not a confidence interval. Shutdown, waiting for memory, queuing, pauses, other orchestration time and changes in cache behavior are outside the estimate.

**Worked example.** The [archived RTX 2080 study](benchmarks/rtx2080-ab.json) has six JSON editing pairs. The median paired saving is 446.66 ms. Starting ON from warm OFF costs an estimated 50.69 s including warmups. It takes 114 requests at the median and 217 under the conservative assumptions. With no latency limits, 100 requests favor OFF, 150 call for another measurement, and 250 favor ON. At 150 ms first text and 600 ms wall time the counts are 0/6 OFF and 6/6 ON. Applying deadlines can change the decision.

**如何理解回本条数。** 先逐对算「关耗时 − 开耗时」，再取中位数。每批预计净节省为「条数 × 单条节省中位数 − 额外准备耗时」。准备耗时按每个加载周期的启动和全部预热相加，已包含预加载。保守条数采用观测到的最小单条节省和最大额外准备成本。以仓库 RTX 2080 的 JSON 编辑为例，关闭组已预热且未设时限时，中位估计 114 条回本，保守估计 217 条。100 条建议关闭，150 条建议复测，250 条建议开启。这些为估算，未实际批量连续生成 250 条，也不包括停机和排队。

## Regression check

Run `python3 tests/audit_planner.py ./target/release/ollama-hud` to replay the saved A/B studies without inference. The Linux CI job runs this after the release build. The Python check independently reconstructs pairing, elapsed-time savings and preparation costs for all priced groups. It rejects an ON decision if the smallest observed saving cannot cover the largest setup cost at the requested volume. The test covers the bundled historical data and supplements, including incomplete studies.

## Design sources

The planner uses original Rust and the existing Lab schema. It incorporates concepts from these projects without vendoring their code or starting their services.

| Upstream | Idea used here | Scope |
| --- | --- | --- |
| [llm-d scheduler](https://github.com/llm-d/llm-d/blob/main/docs/architecture/router/scheduling.md) · Apache-2.0 | Check eligibility before comparing costs | The alternatives are ON and OFF within one controlled study. |
| [GuideLLM metrics](https://github.com/vllm-project/guidellm/blob/main/docs/en/guides/metrics.md#slo-attainment) and [vLLM bench serve](https://docs.vllm.ai/en/latest/cli/bench/serve/#--goodput) · Apache-2.0 | Evaluate simultaneous latency objectives | HUD also demands task checks and reports unknown counts. It makes no live goodput claim. |
| [NVIDIA Dynamo routing](https://docs.dynamo.nvidia.com/dynamo/v1.5.0/knowledge-base/modular-components/router/routing-concepts) · [license](https://github.com/ai-dynamo/dynamo/blob/main/LICENSE) | Compare projected cost under different starting conditions | Here the model uses local setup and elapsed time. |
| [SGLang adaptive speculation](https://github.com/sgl-project/sglang/blob/main/python/sglang/srt/speculative/adaptive_spec_params.py) · Apache-2.0 | Avoid reacting to noisy individual samples | HUD uses observed extremes to withhold uncertain switches between runs. |
| [llama.cpp speculation](https://github.com/ggml-org/llama.cpp/blob/master/docs/speculative.md) and [Ollama timing fields](https://docs.ollama.com/api/generate) · MIT | Keep drafting evidence separate from loading and latency | The planner does not change model internals or toggle a running server. |

On macOS, the cockpit and Lab estimate available memory from free plus inactive Mach pages, following the [psutil convention](https://github.com/giampaolo/psutil/blob/master/psutil/_psosx.py). [XNU](https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/mach/vm_statistics.h) already includes speculative pages in the free count. This avoids a zero reading when the pinned sysinfo version subtracts the compressor. Kernel pressure, swap growth, thermal checks and admission reserves still apply.
