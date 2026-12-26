# Measured experiments

[How to read the results](../../PERF.md) · [Methods](../lab-methods.md) · [简体中文](#复核实测数据)

One Apple M2 study and five Windows exports are embedded in the Rust executable and served by the public site. The web page loads one study at a time. No local inference service or remote charts are required to inspect a result.

| Study | Interactive | Request data |
| --- | --- | --- |
| Apple M2, Qwen3 1.7B, 4 tasks, 6 pairs each | [Replay 1, 20 and 100 requests](https://felixjiashengfu.github.io/ollama-hud/#planner) | [JSON](m2-planner.json) |
| Qwen3 8B, 18 workloads, 6 alternating pairs each | [Acceptance and wall speedup](https://felixjiashengfu.github.io/ollama-hud/#research) | [JSON](rtx2080-ab.json) · [CSV](rtx2080-ab.csv) |
| Qwen3 8B, fixed JSON task at 4 input lengths, 6 pairs each | [Input sweep](https://felixjiashengfu.github.io/ollama-hud/#prefill) | [JSON](rtx2080-input.json) · [CSV](rtx2080-input.csv) |
| Qwen3 8B, original and explicit plain-text prompts, 6 pairs each | [Check the formatting](https://felixjiashengfu.github.io/ollama-hud/#format) | [JSON](rtx2080-format.json) · [CSV](rtx2080-format.csv) |
| Qwen3 8B, 8 edit fractions, 96 strictly correct outputs | [Controlled edits](https://felixjiashengfu.github.io/ollama-hud/#edits) | [JSON](rtx2080-edits.json) · [CSV](rtx2080-edits.csv) |
| Qwen3 8B, native server, 48 slower pairs with all proposed tokens rejected | [Measured zero acceptance](https://felixjiashengfu.github.io/ollama-hud/#rejected) | [JSON](rtx2080-rejected.json) · [CSV](rtx2080-rejected.csv) |

## Apple M2 planner study

The 48 timed requests in [m2-planner.json](m2-planner.json) were measured with the pre-release collector carrying the 0.5.0 version string. The v0.6.0 planner computed the three snapshots in `demo_plans`. Each snapshot projects a different volume from those same pairs with OFF warm and no deadlines. The source contains synthetic prompts, output hashes and task checks. Response text was disabled, private runner ports were removed and local journal identifiers were replaced consistently. The Rust tests recompute the decisions from the raw pairs.

```sh
python3 tests/audit_lab.py docs/benchmarks/m2-planner.json --min-per-group 6
ollama-hud lab --plan docs/benchmarks/m2-planner.json --requests 20
```

## Download and verify

Download [the full Windows archive](windows-lab-v1.zip). It includes the uncompressed studies above, matched Qwen3 sizes, cross-family controls, concurrency, different token caps, independent tuning validation, stress results, errors and exclusions. `provenance.json` identifies the collection builds and the analysis build. The application was improved in stages. We preserved the original measurements and regenerated summaries from saved journals. A collection build hash identifies a binary on the testing computer. A rebuild on another system may differ.

From the repository root, use Python 3.10 or later. The audit requires no Python packages, GPU or Ollama service.

```sh
python tests/verify_evidence.py
# Also verify a previously extracted copy of the archive.
python tests/verify_evidence.py --extracted evidence
python tests/audit_lab.py docs/benchmarks/rtx2080-ab.json --with-csv --min-per-group 6
python tests/audit_lab.py docs/benchmarks/rtx2080-input.json --with-csv --min-per-group 6
python tests/audit_lab.py docs/benchmarks/rtx2080-format.json --with-csv --min-per-group 6
python tests/audit_lab.py docs/benchmarks/rtx2080-edits.json --with-csv --min-per-group 6
python tests/audit_lab.py docs/benchmarks/rtx2080-rejected.json --with-csv --min-per-group 6
```

The archive verifier checks member hashes, bounded file names and sizes, the five embedded exports, request IDs, timing formulas, attributed counters, validation rounds, stress percentiles and regenerated summary tables. A matching checksum cannot establish a machine's identity or the semantic quality of its answers.

After extracting the archive into `evidence/`, open **Research Lab → Experiments → Import** and select a complete JSON file from `evidence/studies/`. Only import data you trust. Imported data receives a new local ID. Original measurements are preserved and local summaries are recomputed. A JSON configuration under `evidence/configs/` starts a fresh run with the CLI. It requires the corresponding installed model and compatible software.

| Location | Contents |
| --- | --- |
| `studies/` | Full experiment JSON and row-level CSV. An ON row has a speedup only if it has a verified OFF partner. |
| `configs/` | Repeatable settings per study. Model digests, typed backend observations and synthetic prompt text are in the study JSON. |
| `tables/studies.csv` | Run IDs, dates, counts, failures, observed capacity, engine startup, model load and sensor coverage. Setup times count each load ID once. Native startup includes weight loading. |
| `tables/workloads.csv` | Paired timing, acceptance, energy, traceability and task checks, grouped by matched configuration. |
| `tables/exceptions.csv` | Request errors, exclusions and interruptions. These levels can overlap. |
| `supplement/` | Separate controls for instrumentation, model residency, first attempts, compatibility tests and browser checks. |
| `manifest.sha256` | SHA-256 of every other member. |

### Repeat measurements

```sh
cargo build --release --locked
# Inspect settings without calling a model.
python tests/run_lab_matrix.py --out plans ab-8b input-8b format-8b plain-256
# Replace the executable with target/release/ollama-hud.exe on Windows.
python tests/run_lab_matrix.py --run --hud target/release/ollama-hud --out new-results ab-8b input-8b format-8b plain-256
# Use a separate installed model directory when needed.
target/release/ollama-hud lab --models /path/to/models --config evidence/configs/ab-8b.json --output repeated.json --csv repeated.csv
```

Each engine uses a private loopback port. The script stops after a partial or failed result for review. Check the exported record, then request the remaining studies in a new directory. Running the matrix uses real local resources. Avoid concurrent GPU work. The optional `code-check` task saves the synthetic code response to inspect formatting. Never execute arbitrary model output.

The [dual-service probe](../../tests/perf_dual.py) starts two private one-slot servers using the same local `qwen2.5:0.5b` digest. One requests N-gram and the other keeps speculation off. It checks headroom for both runners and submits all requests sequentially. The optional `--spec` repeats the original five-pair script only after the two dashboards have verified separate runners. Use a new output file.

```bash
python tests/perf_dual.py --hud target/release/ollama-hud --models /path/to/models --spec --out dual.json
python tests/perf_hud_proxy.py --hud target/release/ollama-hud --model qwen3:0.6b --idle-test --pairs 3 --out idle.json
```

The first dual-service probe saw both runners in both HUDs. The archive retains this failure and its rerun. An earlier helper read an absent slot array as zero. Disregard that placeholder. Verify the `before` and `after` snapshot flags in the revised probe. For the independent Ornith controls compare `draft_evidence` from `ornith-evidence` and `ornith-no-trace`. The verifier checks the discrepancy in the accepted counts with and without detailed tracing.

For an installed dense Qwen3 8B model and a compatible bundled server, the native controls are `edit-direct`, `plain-direct`, `edit-direct-12` and `plain-direct-12`. They hold the draft limit at 16 while crossing six- and twelve-token matching with the original and explicit line-format prompts. Use the corresponding configuration from the archive to check the actual settings. The standard Ollama controls are separate. Each A/B comparison verifies the runtime settings independently.

### Measure the cost of observing inference

Run one probe at a time on an idle system. These optional probes use real models. The proxy probe compares two HTTP paths with collectors running in both. The residency test takes at least 70 seconds per pair. The Rust observer test holds the Lab safety probes and warm engine constant. It switches the additional HUD collectors, snapshot serialization and in-memory recording as a group. Each block starts after two seconds of idle time. The reversed block checks whether a timing difference follows the first task.

```sh
python tests/perf_hud_proxy.py --hud target/release/ollama-hud --model qwen3:8b --pairs 16 --out proxy-8b.json
python tests/perf_hud_proxy.py --hud target/release/ollama-hud --model qwen3:0.6b --pairs 3 --idle-test --out idle.json
HUD_TEST_MODEL=qwen3:8b HUD_TEST_JSON=observer-8b.json cargo test --locked --release --lib measure_live_collectors -- --ignored --nocapture --test-threads=1
HUD_TEST_REVERSE=1 HUD_TEST_MODEL=qwen3:8b HUD_TEST_JSON=observer-reversed.json cargo test --locked --release --lib measure_live_collectors -- --ignored --nocapture --test-threads=1
```

The Rust probes use the local server to inspect the installed model. To select an alternate installed library, set `HUD_TEST_MODELS` to its path for the observer probe or pass `--models` to the Python script. In PowerShell use `$env:HUD_TEST_MODEL = 'qwen3:8b'` and the corresponding output and library variables in a dedicated shell. Each observer output must be a new filename.

### Recreate the figures

Use NumPy and Matplotlib. Each image has a manifest recording tool versions, its inputs and the plotted quantities. Choose a new output directory.

```sh
python tests/lab_figures.py --main docs/benchmarks/rtx2080-ab.json --by-size evidence/studies/ab-06b.json evidence/studies/matched-4b.json docs/benchmarks/rtx2080-ab.json --stress evidence/studies/stress-8b.json --input-sweep docs/benchmarks/rtx2080-input.json --format-control docs/benchmarks/rtx2080-format.json --edit-sweep docs/benchmarks/rtx2080-edits.json --lookup-pair evidence/studies/plain-direct.json evidence/studies/plain-direct-12.json --out figures-rebuilt
```

[Task results](figures/paired-workloads.svg) · [Across sizes](figures/acceptance-by-size.svg) · [Input length](figures/input-cost.svg) · [Output format](figures/format-control.svg) · [Edit sweep](figures/controlled-edits.svg) · [Native settings](figures/native-matches.svg) · [Five-minute run](figures/sustained-8b.svg)

The original Apple M2 data remain in [m2-prefix.json](m2-prefix.json) and [m2-parallel.json](m2-parallel.json). They predate verified per-request attribution and have a different software and hardware scope.

## 复核实测数据

[Apple M2 批次规划](m2-planner.json)保留 48 次计时请求、合成提示词、回答摘要和校验结果，未保存回答全文。采集时的开发版仍标记为 0.5.0。v0.6.0 读取相同配对，生成 1、20、100 条三份规划。已移除临时端口并统一替换本地记录标识。

监控开销分三部分复核。代理实验只改变 HTTP 请求路径，后台采集实验只开关附加采集、广播与内存录制，追踪实验另测后端的逐轮日志。实验室的资源保护在所有推理测量过程中保持开启。空闲驻留实验比较 30 秒与 90 秒设置，在空闲 35 秒后检查模型是否仍加载。请串行运行，避免其他任务占用同一设备。

对比[逐字正确的八档实验](https://felixjiashengfu.github.io/ollama-hud/#edits)和[全部拒绝的原生后端实验](https://felixjiashengfu.github.io/ollama-hud/#rejected)。后者使用直连模板、匹配长度 6、草稿上限 16，所有点的横坐标均为 0%。前者的 100% 修改组没有候选，采纳率为 N/A。两者仅用于读图对照。更换后端、参数与提示词引入了多个变量。

[纯文本格式对照](https://felixjiashengfu.github.io/ollama-hud/#format)使用四个提示词和相同的严格校验规则。另有一份独立的[逐请求回放](https://felixjiashengfu.github.io/ollama-hud/?recording=drafts)，可核对有候选、无候选和取消的显示差别。该回放没有 A/B 基准，不能报告加速比。

[完整数据包](windows-lab-v1.zip)包含同名实验 JSON、逐请求 CSV、独立复测配置、汇总表、异常与构建信息。推荐先看 [18 项任务](https://felixjiashengfu.github.io/ollama-hud/#research)，再看[固定 JSON 的长短输入对照](https://felixjiashengfu.github.io/ollama-hud/#prefill)。点击散点可核对两组请求。缺失读数不能填零，并发槽位不作为独立重复，输出一致也需要另行核验任务。

在仓库根目录运行 `python tests/verify_evidence.py`，无需下载模型即可重算检查。实验使用相同合成任务的重复观测，结果适用于记录中的机器与设置。Windows 结果只包含可测的 GPU 板卡能耗，未扣除空闲功率。早期 M2 文件单独保留。

解压后，用本机研究实验室的「实验管理 → 导入」打开 `studies` 下的 JSON。要重新执行实验则选 `configs` 下的同名配置。可用 `--models` 指定本机已有模型库。复测前请检查模型摘要、量化、实际槽位、预热、缓存和采样设置。新增的 `code-check` 只为检查公开合成代码题的输出格式而显式保存回答，其他实验默认只保存摘要。
