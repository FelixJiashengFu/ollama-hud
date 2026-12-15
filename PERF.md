# HUD performance notes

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
