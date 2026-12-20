# HUD performance notes

## Batch inference

Measured on an Apple M2 with 16 GiB unified memory, macOS 27.3, Ollama 0.40.25 (Metal, one parallel slot) and `qwen2.5:0.5b` Q4_K_M, digest prefix `a8b0c5157701`. The two policies use the same release binary. The baseline sends each prompt in input order. The other policy groups shared prefixes. Both generate all nine answers, then return them in input order. No responses are cached by the HUD.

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
