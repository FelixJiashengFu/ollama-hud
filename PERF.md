# HUD performance notes

[Prefix and preload trials](docs/benchmarks/m2-prefix.json) · [Parallel, merge, calibration and draft trials](docs/benchmarks/m2-parallel.json)

These measurements were collected during development of v0.4.0. The JSON files contain timings, settings and match counts. The screenshots in both READMEs come from separate live sessions. The three Python scripts are included in the release archives under `tests/`. When using an extracted archive skip the Cargo build step and pass `--hud ./ollama-hud` on macOS or Linux or `--hud .\ollama-hud.exe` in PowerShell to `perf_parallel.py` and `perf_batch.py`.

## Parallel batches and drafts

These measurements used the same M2 and model described below, with four Ollama runner slots and 2,048 context tokens per slot. All values are medians of warm trials. Timing covers the full process for CLI batches and the streaming HTTP request for single prompts. There was no cloud fallback.

| Workload | Baseline | Updated | What changed |
| --- | ---: | ---: | --- |
| 4 independent generations, 96 tokens each | 3,135 ms | 1,106 ms | 1 to 4 in-flight requests, 5 pairs |
| Same batch, aggregate generated tokens/s | 122.5 | 347.3 | 384 actual tokens in both arms |
| Same batch, median per-request TTFT | 10.7 ms | 23.7 ms | Dispatch to first content, excluding HUD queue |
| 4 prompts with two exact repeats | 3,182 ms | 1,611 ms | 4 to 2 real generations, 1 in flight, 3 pairs |
| Copy a record, first 128 tokens | 1,148 ms | 244 ms | N-gram drafts, 5 pairs |
| Edit one value in a record, first 128 tokens | 1,106 ms | 348 ms | N-gram drafts, 5 pairs |
| Free-form explanation, first 128 tokens | 1,131 ms | 1,240 ms | N-gram drafts, 5 pairs |

### What to use

- **Parallel requests** raised aggregate throughput 2.83× on four short-input, long-answer jobs. Compare output as well as time. Only 5 of 20 parallel answers matched the sequential version byte for byte with seed 42. Even a separate zero-temperature probe differed for 2 of 4 answers. The default stays at one in flight. A server with one slot may queue extra work instead of accelerating it. The scheduler bounds in-flight requests, preserves original indices and respects consumer backpressure. The CLI sorts output by index. HTTP results stream in completion order.
- **Calibration** is a quick throughput probe. It uses one warmup and two passes in opposite order (1, 2, 4, 4, 2, 1), with four synthetic questions per pass at each width and a 32-token cap. On this machine the lower of each width’s two rates was 121, 147 and 319 tok/s. The recommendation was 4. The HUD picks the smallest width reaching 90% of the best conservative rate. Long shared inputs may benefit more from the original sequential prefix grouping.
- **Merging** explicitly requests one answer for each identical input in the same batch. All 12 returned answers matched in the serial comparison. The merged workload generated half as many tokens and reused two answers. Only the original generations contribute to throughput, cache totals and TTFT. If any generation omits a required count, that total stays null. The output budget includes all copies.
- **Speculative decoding** helped when long stretches of input survived in the answer. The negative control was about 9.7% slower. The same model produced matching text across 15 of 15 paired outputs in these tests. All three tasks used seed 42, temperature 0 and a 128-token cap, so these measurements do not establish full-document accuracy. N-gram drafting is experimental and off by default. Check the actual runner log for initialization and draft acceptance. The HUD reports the most recent task with a draft count, which may precede the current request.

### Reproduce on your machine

Use two separate invocations of `ollama-hud launch --parallel 4`, one with `--speculative`. The extra model instance uses memory. In the commands below replace the two example ports with the **Ollama** ports printed at launch. Confirm that the experimental backend actually initialized before interpreting results. Shut down one instance for unambiguous dashboard log attribution. These scripts use synthetic prompts and the Python standard library.

```sh
cargo build --locked --release
python3 tests/perf_parallel.py --port 18435 > parallel.json
python3 tests/perf_parallel.py --port 18435 --merge --parallel 1 --pairs 3 > merge.json
python3 tests/perf_spec.py --baseline 18435 --spec 18436 > drafts.json
```

The parallel comparison above used `--baseline` pointing to the previous binary from `1834874`. Without it the same script runs the new CLI in serial mode as the control. Each arm warms up before timing, and the run order alternates. An optional duplicate is never looked up across requests. The UI compares the most recent successful batch in this tab only, with exact matching prompts and generation settings. Changing schedules, concurrency or merging is allowed. “Identical answers” compares the visible response string. Timing and exact equality are independent of answer quality.

## Batch inference

Measured on an Apple M2 with 16 GiB unified memory, macOS 27.3, Ollama 0.40.25 (Metal, one parallel slot) and `qwen2.5:0.5b` Q4_K_M, digest prefix `a8b0c5157701`. The two policies use the same release binary. The baseline sends each prompt in input order. The other policy groups shared prefixes. Both generate all nine answers and return them in input order. These runs use serial execution with merging off.

| Median across five paired runs | Input order | Prefix order |
| --- | ---: | ---: |
| Shared regional log, total CLI wall time | 3,205 ms | 1,675 ms |
| Same workload, total Ollama prefill time | 2,959 ms | 1,433 ms |
| Same workload, cached input tokens out of 13,707 | 8,088 | 11,103 |
| Same workload, decode time for 28 output tokens | 172 ms | 177 ms |
| Control without regional log, total CLI wall time | 1,095 ms | 1,052 ms |

The shared-log workload completed **47.7% sooner**. In that test the runner reused more prompt tokens and spent less time on prefill. Decode time varied slightly, with no measured speedup. Without the common background, Ollama already cached most reusable input. The 3.9% difference in that control was small and the ranges overlapped. Results depend on runner cache behavior, prompt order and the ratio of input to output. This is a batch scheduling comparison, not a prediction of throughput for a single chat.

The workload uses three airport logs, three questions per airport, interleaved by question. Each pair starts both policies from a fresh unload and empty-prompt preload, outside the timed interval. Wall time includes process startup, requests and JSON output. The order alternates AB and BA. Context is 2,048 tokens, output cap 16, seed 42. Each pair returned byte-identical answer text at all nine indices in both workloads. This checks consistency only. Small models can still answer the questions incorrectly.

| Workload and order | Wall time by pair (ms) |
| --- | --- |
| Shared, input | 3205, 3179, 3264, 3209, 3198 |
| Shared, prefix | 2224, 1701, 1662, 1675, 1667 |
| Control, input | 1095, 1110, 1095, 1091, 1125 |
| Control, prefix | 1053, 1049, 1097, 1047, 1052 |

### Reproduction

Use a dedicated local Ollama instance with the model installed. **Each comparison unloads the selected model repeatedly.** The script uses only the Python standard library. Set `--port` if Ollama runs on a different loopback port, or use `--print-input` to inspect the prompts without reaching Ollama.

```sh
cargo build --locked --release
python3 tests/perf_batch.py --model qwen2.5:0.5b > shared.json
python3 tests/perf_batch.py --model qwen2.5:0.5b --no-background > control.json
```

The CLI writes its report to stdout and progress to stderr. Each result includes original `index`, `response`, optional `thinking`, measured `ttft_ms` and `elapsed_ms`, and Ollama statistics when available. `cached_tokens` is the upstream `prompt_eval_cached_count` and remains null on runners that omit it. TTFT starts when the individual request is sent, excluding time behind earlier items. Compare total CLI wall times for the full batch.

For an independent preload check, unload and verify the model is absent in `/api/ps` before each trial. In the warm arm, send an empty [Generate request](https://docs.ollama.com/api/generate) with `stream:false`, `keep_alive:"10m"` and `options.num_ctx:2048`. Then stream “What is water?” through the HUD proxy with context 2,048, seed 42 and a 16-token cap. Five alternating pairs gave median first-token waits of 593 ms cold and 65 ms after preloading. The preload itself took 542 ms. It shifts the loading cost to an earlier idle period.

For UI regression checks, follow the Playwright setup below, then run `node tests/engine.mjs http://127.0.0.1:8765/` against a live Rust HUD with a model listed. The test intercepts generation requests in the browser.

## Monitoring overhead

Comparison against Git revision `8e9a8f2` using the bundled Gemma recording on one Windows x64 PC. These numbers describe monitor overhead. The model was not running during these benchmarks.

| Workload | Baseline | Updated | Change |
| --- | ---: | ---: | --- |
| Main HUD paints in 6 s | 177 | 46 | Finite transitions after new samples |
| Main HUD paints in 6 s with reduced motion | 181 | 5 | Draw the sampled value directly |
| Offscreen trend paints in 6 s | 23 | 0 | Skip offscreen canvases |
| Replay SSE data events in 6 s | 98 | 7 | Suppress unchanged frames. Both runs contained 7 distinct snapshot timestamps |
| GET /api/history, median batch mean | 1.302 ms | 0.386 ms | Serialize typed samples directly |
| GET /api/snapshot, median batch mean | 0.180 ms | 0.159 ms | Small and sensitive to noise |
| Synthetic stream burst, three trials | 1198 / 1183 / 1165 ms | 12 / 2 / 2 ms | Batch output and scroll changes |

## Repeating the checks

* Use a 1440 × 930 Chromium viewport, Chinese locale, the static demo and the default cockpit. After a 2.1 s warmup, count Canvas 2D `clearRect` calls per canvas for six seconds. Repeat with reduced motion. The updated timeline adds lightweight range and style updates even between frames. The browser reported more layout passes, but less main-thread task time in the normal-motion sample (0.87 s to 0.28 s). Counts vary with scheduling.
* Build both releases with `cargo build --locked --release`. Serve the same `demo/demo.json` on loopback with `--push-ms 50` and start the recorder. Use one persistent HTTP connection, six warmups per route and five batches of 100 sequential requests, reading the complete bodies. Count SSE data events for six seconds from connection, excluding keep-alives. At the default 250 ms interval there are fewer duplicates to remove. The recorder retains its own cadence.
* For the burst, show the output in Bench Lab. Feed `streamFlight` one in-memory NDJSON response with 1,000 identical 14-character response chunks and a final statistics line. Check the entire output each time. Timing covers parsing and DOM updates through function return, excluding network time, model generation and subsequent browser painting.
* Recording exports now clone frame handles under the read lock and serialize on a blocking worker. A second concurrent export gets HTTP 429. Lock contention was intermittent in the baseline, so there is no numerical latency claim for this change.

## Regression tests

Run `cargo test --locked --all-targets`. The browser checks are optional development tests. With Node, `playwright-core` (tested with 1.66.0) and a local Chromium executable in `CHROMIUM_PATH`, run `node tests/web.mjs`. To include synchronization across two browser windows, start the bundled Rust replay and pass its loopback URL as the first argument. Tests check paused paints, seeking, playback speed, the peak frame, responsive layouts, comparison, CSV export, sample inspection and streaming text. No browser dependencies are needed to run the HUD.
