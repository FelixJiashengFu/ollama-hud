# Ollama HUD

**English** · [简体中文](README.zh-CN.md) · [Web replay demo](https://felixjiashengfu.github.io/ollama-hud/) · [Hugging Face mirror](https://huggingface.co/spaces/felixfufu723/ollama-hud) · [GitHub Releases](https://github.com/FelixJiashengFu/ollama-hud/releases)

<a href="https://github.com/FelixJiashengFu/ollama-hud#start-of-content" title="Open the repository and select Star at the top right"><img src=".github/star.svg" width="192" height="36" alt="Star on GitHub · ollama-hud"></a>

[![CI](https://github.com/FelixJiashengFu/ollama-hud/actions/workflows/ci.yml/badge.svg)](https://github.com/FelixJiashengFu/ollama-hud/actions/workflows/ci.yml)
[![License MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

**Profile local [Ollama](https://ollama.com/) inference and decide when speculative decoding pays off.** Watch a request as it runs, compare matched trials and check the answers before changing a setting. The Rust engine powers the desktop app, web cockpit, terminal and CLI.

**[Try Batch planner in your browser](https://felixjiashengfu.github.io/ollama-hud/#planner)** · [Download v0.6.0](#download-v060) · [Desktop setup](desktop/README.md) · [Quick start](#install-and-start)

[![Watch Ollama HUD compare the cost of drafting on a real Apple M2](docs/views/batch-planner-video.webp)](https://felixjiashengfu.github.io/ollama-hud/watch/?lang=en)

[Watch the 84-second walkthrough · English narration and captions](https://felixjiashengfu.github.io/ollama-hud/watch/?lang=en)

## Should you switch for the next batch?

On an Apple M2, Qwen3 1.7B corrected two typos in all twelve attempts. Drafting saved a median **141 ms per request**. Starting and warming the drafting engine took **1.66 s**. With the baseline already warm, the same measurements lead to three different decisions.

| Consecutive requests | Estimated net saving | Decision | Why |
| ---: | ---: | --- | --- |
| 1 | −1.52 s | Keep off | Setup costs more than the request saves. |
| 20 | +1.16 s | Retest | The median clears setup, but the most conservative estimate falls short. |
| 100 | +12.44 s | Enable | Even the smallest saving covers the highest setup cost over this batch. |

![Ollama HUD 0.6.0 in use on Apple M2. For 100 requests, the planner recommends drafting for text correction and retesting three other workloads.](docs/views/planner-en.png)

**The largest speedup came with a failed check.** Markdown editing reached a median 2.08× speedup across the six pairs. None of the twelve answers passed the full-text validator. The planner withholds a setting recommendation for that task.

The table projects three batch sizes from **six measured OFF/ON pairs** for one fixed correction prompt. Each arm used two warmups, a 1,024-token context and a 128-token output cap. Estimates exclude shutdown, queueing and other overhead. The [M2 study](docs/benchmarks/m2-planner.json) uses the native llama-server bundled with Ollama 0.40.21. [Read the method](docs/batch-planner.md).

<details>
<summary><strong>Inspect the break-even calculation and prepare a retest</strong></summary>

In **Research Lab → Advisor → Batch planner**, enter your request count and optional first-text and wall-time limits. Choose **Review & retest** to see the setup cost and output checks. The median estimate breaks even at 12 requests. Using the smallest measured saving and highest setup time raises that to 35. With a matching local model, **Open in editor** prepares a fresh A/B experiment. You decide when to start it.

<img src="docs/views/planner-detail-en.png" width="660" alt="Measured setup cost, twelve-request median and thirty-five-request conservative thresholds, output checks and retest controls">

</details>

The [browser replay](https://felixjiashengfu.github.io/ollama-hud/#planner) switches between three recorded plans. Calculate any batch size locally from an exported study, even with no model running.

```sh
ollama-hud lab --plan docs/benchmarks/m2-planner.json --requests 100
ollama-hud lab --plan docs/benchmarks/m2-planner.json --retest correction --output retest.json
```

## Download v0.6.0

| Platform | Desktop app | CLI |
| --- | --- | --- |
| Windows x64 | [ZIP](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-desktop-0.6.0-win32-x64.zip) | [ZIP](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-x86_64-pc-windows-msvc.zip) |
| macOS Apple Silicon | [ZIP](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-desktop-0.6.0-darwin-arm64.zip) | [tar.gz](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-aarch64-apple-darwin.tar.gz) |
| macOS Intel | [ZIP](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-desktop-0.6.0-darwin-x64.zip) | [tar.gz](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-x86_64-apple-darwin.tar.gz) |
| Linux x64 | [tar.gz](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-desktop-0.6.0-linux-x64.tar.gz) | [tar.gz](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-x86_64-unknown-linux-gnu.tar.gz) |

[SHA-256 checksums for all packages](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/SHA256SUMS.txt).

Downloads include recorded examples. Desktop opens offline replay immediately. Live inference needs a local Ollama installation and model weights.

**[v0.6.0 release notes](https://github.com/FelixJiashengFu/ollama-hud/releases/tag/v0.6.0)** · [Explore measured pairs in your browser](https://felixjiashengfu.github.io/ollama-hud/#research) · [Research Lab guide](docs/research-lab.md) · [How measurements work](docs/lab-methods.md) · [Draft attribution](docs/draft-telemetry.md) · [Reproduction and results](PERF.md)

## When does N-gram drafting help?

**JSON editing reached a median 2.50× speedup** on one RTX 2080 with Qwen3 8B Q4_K_M. All twelve JSON outputs passed a field-by-field check. On the same machine the free-writing task proposed zero draft tokens in every trial. A five-percent edit test accepted every proposed token, yet all outputs hit the cap before passing the complete-task check. The Lab shows these outcomes separately.

![Live Research Lab on Windows. Each point links a measured draft acceptance rate with the OFF/ON elapsed-time ratio of the same task. The workload chart includes requests with no proposals.](docs/views/research-en.png)

Press **Alt+L** from the HUD or open **Research Lab**. Select a point to inspect both request IDs, first text, decode time, cache hits, output checks and draft evidence. The browser demo opens a read-only study. Use a package above to start a study locally.

| Task | Accepted / proposed | Acceptance | Median OFF | Median ON | Paired speedup |
| --- | ---: | ---: | ---: | ---: | ---: |
| Edit JSON | 198 / 288 | 68.75% | 746 ms | 300 ms | 2.50× |
| Edit Markdown | 126 / 576 | 21.88% | 745 ms | 522 ms | 1.44× |
| Correct spelling | 120 / 576 | 20.83% | 742 ms | 531 ms | 1.40× |
| Copy, capped prefix | 264 / 1,920 | 13.75% | 1,968 ms | 1,665 ms | 1.18× |
| Free generation | 0 / 0 | N/A | 1,919 ms | 1,842 ms | 1.03× |

Windows 11, Ollama 0.40.21, CUDA, 2,048 context, up to 128 output tokens, two warmups per arm and six alternating pairs per task. Speeds use the median of individual ratios. The first two time columns are independent medians, so dividing them can give a different number. A timing difference with no proposals cannot be credited to accepted drafts. Copy ranged from 0.49× to 1.43×. [Full JSON](docs/benchmarks/rtx2080-ab.json) · [Request CSV](docs/benchmarks/rtx2080-ab.csv) · [All 18 workloads](docs/benchmarks/figures/paired-workloads.svg)

```sh
cargo build --locked --release
# Start Ollama separately, then launch the local HUD.
cargo run --locked --release -- serve --open
# In another shell, inspect the engines and installed models.
cargo run --locked --release -- lab --catalog
# Requires the exact local tag. This creates 216 timed requests plus warmups.
cargo run --locked --release -- lab --config docs/benchmarks/rtx2080-ab.json --output results.json --csv results.csv
python tests/audit_lab.py results.json --min-per-group 5 --with-csv
```

The scheduler uses private loopback processes and never switches a running server's settings. Pause, resume, queue or cancel from **Experiments**. Study results stay local. Model responses are omitted by default. **Auto-tuning** retests candidates independently. **Models**, **Context & KV**, **Stability**, **Energy**, **Diagnostics** and **Regression** use recorded data and show unavailable measurements as N/A.

![Two real requests compared by client timing, runner duration and output validation, with unavailable phases left empty.](docs/views/timeline-en.png)

## Why counting accepted tokens matters

In a controlled edit test, Qwen3 8B changed 0–100% of the same 20 rows. **All 96 answers matched the full reference**. Editing 20% of the rows gave **98/144** accepted draft tokens per ON request and a **2.61×** median speedup. Editing 60% gave a higher acceptance rate, **44/48**, yet only **1.39×**. The number of proposed tokens had fallen by two thirds. At 100% edits, there were no proposals and the measured ratio was 0.997×.

![Eight controlled changes, with per-request accepted and rejected counts, weighted acceptance, and all 48 wall-time ratios.](docs/benchmarks/figures/controlled-edits.svg)

[Inspect all edit fractions](https://felixjiashengfu.github.io/ollama-hud/#edits) · [Measured JSON](docs/benchmarks/rtx2080-edits.json) · [CSV](docs/benchmarks/rtx2080-edits.csv)

[See a real slowdown at 0% acceptance](https://felixjiashengfu.github.io/ollama-hud/#rejected). A separate native-server run with a six-token match and a 16-token draft cap proposed 18,252 tokens and accepted none. **All 48 pairs were slower with drafting.** The 96 outputs failed strict formatting checks. Each pair had matching output hashes. Only compare the two arms within this configuration, since the native template and prompts differ from the plain-text study.

## Same acceptance, different speedup

What if the model edits exactly the same JSON object after reading a longer input? With Qwen3 8B at a fixed 8,192-token capacity, **all 48 answers were identical and passed validation**. Every ON request accepted 33 of 48 proposals. Across four input sizes the median wall speedup fell from **2.38× to 1.14×** while the decode throughput ratio stayed between 2.73× and 2.80×. Prefill accounted for about 20% of ON time at 105 tokens and 92% at 6,538.

[Open the interactive input study](https://felixjiashengfu.github.io/ollama-hud/#prefill) · [Input JSON](docs/benchmarks/rtx2080-input.json) · [CSV](docs/benchmarks/rtx2080-input.csv) · [Full experiment archive](docs/benchmarks/windows-lab-v1.zip)

![The same edit at four measured input lengths. Decode speeds up consistently, while the relative saving on the entire request shrinks.](docs/benchmarks/figures/input-cost.svg)

Select **Input sweep · 8K** to repeat the test. Use **Groups passing task checks** to separate validated work from incomplete output. For an existing model library outside the usual location, `ollama-hud lab --models /path/to/models --catalog` uses a temporary inventory service. No setting changes are required on the existing server.

The [results](PERF.md) also cover a 12B model with partial GPU offload, two-slot inference, output caps up to 512, a 32,768-token context on 0.6B and a five-minute 8B stability run. The [data guide](docs/benchmarks/README.md) explains how to verify the archive on a machine without a GPU.

## Check the answer before trusting the gain

On the same 12-line record, Qwen3 8B added two spaces before each newline. The original prompts failed all 24 exact checks across both arms. Explicitly asking for plain text and LF separators produced **24/24 exact answers**. The median OFF/ON wall ratios were **5.81× for copying** and **4.87× for changing one digit**. All four prompts had the same 512-token cap. Prompt wording and the output tokens both changed, so the experiment cannot isolate whitespace as the cause.

[Inspect all 24 pairs](https://felixjiashengfu.github.io/ollama-hud/#format) · [JSON](docs/benchmarks/rtx2080-format.json) · [CSV](docs/benchmarks/rtx2080-format.csv) · [Figure](docs/benchmarks/figures/format-control.svg)

To try this locally, choose **Formatting control · 512 tokens** in a speculation benchmark. Select the task checks filter to keep only fully validated groups.

[Replay four real requests](https://felixjiashengfu.github.io/ollama-hud/?recording=drafts) to see Qwen2.5 0.5B report 35/35, 101/181 and zero proposals. The last request was cancelled. Its draft counts stay unavailable. [Download the recording](demo/draft-flights.json).

## Earlier Apple M2 measurements

The following results were collected for v0.4.0. They are a historical reference on different hardware and are not pooled with the CUDA measurements.

Four independent requests generated **384 tokens in 1.11 s** at four-way concurrency, down from 3.13 s sequentially. Aggregate throughput rose from **122.5 to 347.3 tok/s**. The median first-token wait per dispatched request rose from 10.7 to 23.7 ms. Only **5 of 20** paired answers matched exactly with the same seed, so serial execution remains the default.

![Live Bench Lab showing the three calibration profiles, batch throughput, first-token latency and an answer comparison](docs/views/parallel-en.png)

*One live run in v0.4.0. The table below reports medians from separate controlled trials. The [online demo](https://felixjiashengfu.github.io/ollama-hud/) uses recorded telemetry.*

### Which optimization helps?

Apple M2 · 16 GiB unified memory · Metal · Ollama 0.40.25 · `qwen2.5:0.5b` Q4_K_M · 2,048-token context. Each row compares paired runs on the same machine. Five pairs per row, except three for duplicate merging.

| Workload | Baseline → setting | Median elapsed time | Change |
| --- | --- | ---: | ---: |
| 4 independent requests, 96 tokens each | Serial → 4 parallel | 3,135 → 1,106 ms | **64.7% less** |
| 9 questions with shared background | Input order → prefix groups | 3,205 → 1,675 ms | **47.7% less** |
| Same questions without the shared background | Input order → prefix groups | 1,095 → 1,052 ms | 3.9% less, ranges overlap |
| 4 requests including 2 exact repeats | Generate all → reuse 2 answers | 3,182 → 1,611 ms | 49.4% less |
| Copy a record, first 128 tokens | N-gram drafts off → on | 1,148 → 244 ms | **78.7% less** |
| Edit one value, first 128 tokens | N-gram drafts off → on | 1,106 → 348 ms | **68.5% less** |
| Free-form explanation, first 128 tokens | N-gram drafts off → on | 1,131 → 1,240 ms | **9.7% more** |

Prefix grouping preserved all 45 paired answers on the shared-background workload. Drafting preserved all 15 paired outputs at temperature 0 across the three single-request tasks. Exact matches measure consistency. Check answer quality separately. Preloading moved about 542 ms of work ahead of the request, reducing the subsequent first-token wait from 593 to 65 ms.

[Methods and limits](PERF.md) · [Raw batch and preload measurements](docs/benchmarks/m2-prefix.json) · [Raw parallel, merging and draft measurements](docs/benchmarks/m2-parallel.json)

## What a recording can tell you

![English Cockpit view during the recorded Gemma 4 decode phase, with throughput, context, and GPU memory on the main flight display](docs/views/cockpit.webp)

The bundled replay follows `gemma4:12b-it-qat` on an NVIDIA RTX 2080 with 8 GiB of VRAM and an AMD Ryzen 9 9950X3D. The file contains **56 snapshots across 56.852 seconds**, a separate history window of 600 samples, and two flight records. One request took more than 51 s to load before it generated its first token. The replay summary reports a 57.9 s loop, including a one-second hold on its final frame, and a peak observed live rate of 20.57 tok/s. The table gives the requests’ recorded average rates.

| Recorded request | Load | Time to first token | Prefill | Decode | Output tokens | Recorded CPU + GPU energy |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Shorter load | 0.006 s | 0.445 s | 90.09 tok/s | 16.32 tok/s | 328 | 5,017 J |
| Longer load | 51.78 s | 52.36 s | 75.41 tok/s | 14.01 tok/s | 324 | 10,862 J |

Both records have `cold: false`, so the table describes an observed difference in loading time. Use repeated controlled runs to attribute that difference to a cause or compare machines. Values are from the two `flights` entries. [Bundled recording](demo/demo.json)

```sh
ollama-hud replay-info demo/demo.json
ollama-hud serve --open --replay demo/demo.json
ollama-hud tui --replay demo/demo.json
```

The public demo plays the bundled file in the browser. A local `serve --replay` session feeds the same recording to the Web dashboard, terminal clients and HTTP endpoints. Run in live mode for your own measurements.

## Install and start

### Run the replay or monitor your machine

Building from source requires Rust 1.88 or later. The replay runs without Ollama. For live monitoring, start Ollama locally and have a model installed. Any local model works for getting started. The examples below use `qwen3:4b`. [Install Rust](https://rustup.rs/)

```sh
git clone https://github.com/FelixJiashengFu/ollama-hud.git
cd ollama-hud

# Replay the recorded session
cargo run --locked --release -- serve --open --replay demo/demo.json

# Or start live monitoring in another run
cargo run --locked --release -- serve --open
```

Use the loopback address printed in the terminal, normally <http://127.0.0.1:8765/>. On machines without a graphical session, omit `--open`. To create live activity from a separate terminal, run the following commands or use the Web generation panel.

```sh
ollama pull qwen3:4b
ollama run qwen3:4b
```

To put the HUD executable on your Cargo bin path, run `cargo install --path . --locked`. A source checkout also includes `./start-cockpit.sh` for macOS and Linux and `Start-Cockpit.cmd` for Windows. The launchers open a loopback-only dashboard by default. Pass `--open --lan` explicitly for phone access. The Windows launcher can fall back to the legacy Deno and PowerShell server from a source checkout. That fallback provides Web telemetry, generation and history. The terminal UI, recording, Prometheus and shared persistent flight records are provided by the Rust engine.

### Release package targets

Download the CLI archive for your platform above. Extract it and run `./ollama-hud --open` on macOS or Linux, or `.\ollama-hud.exe --open` in PowerShell. Live inference requires local Ollama and a model.

| Platform | Target | Archive name |
| --- | --- | --- |
| Windows x64 | `x86_64-pc-windows-msvc` | `ollama-hud-x86_64-pc-windows-msvc.zip` |
| macOS Apple Silicon | `aarch64-apple-darwin` | `ollama-hud-aarch64-apple-darwin.tar.gz` |
| macOS Intel | `x86_64-apple-darwin` | `ollama-hud-x86_64-apple-darwin.tar.gz` |
| Linux x64 | `x86_64-unknown-linux-gnu` | `ollama-hud-x86_64-unknown-linux-gnu.tar.gz` |

[Releases](https://github.com/FelixJiashengFu/ollama-hud/releases) · [Build and packaging workflow](.github/workflows/release.yml)

## Web views and language

Use **Layout** to switch views and the language control to switch between English and Simplified Chinese. These preferences are saved in the current browser. View changes affect panel arrangement and visual density while preserving the telemetry source and current session.

| View | When to use it |
| --- | --- |
| **Cockpit** | Read live throughput, GPU load and context from the original fighter-jet instrument layout. |
| **Operations** | Keep live metrics and recent flights visible in a light console. |
| **Bench Lab** | Put generation controls and the latest traces close together while testing prompts, context and thinking modes. |
| **Compact** | Fit more readings and tables into smaller spaces with a low-glare layout. |

Open **Guides** in the Web toolbar for walkthroughs on connecting, reading latency and throughput, running repeatable benchmarks, diagnosing context and KV-cache pressure, interpreting thinking and tool use, exporting recordings, and setting up phone access or Prometheus. Interface terminology follows the selected language. Model tags, API field names, units and raw diagnostics retain their source spelling.

### Inspect a run

* **Pause on a spike.** Launch `Start-Replay.cmd` on Windows or use `ollama-hud serve --open --replay demo/demo.json`. The timeline shows sampled decode throughput. **Peak** pauses at the highest sampled rate, which can differ from the runner’s own peak. Drag to pause at a specific time. With the slider focused, use the arrow keys for one second or hold Shift for five. Choose 0.25× to 4× from the menu.
* **Check related readings.** Hover or tap a trend, or focus the chart and use the arrow keys. Read the CPU, GPU, memory, power and temperature sampled together. Escape hides the cursor. The main readouts follow the selected frame. The log and comparison selectors cover the whole recording.
* **Compare benchmarks.** Save two runs in Test Flight, then pick A and B. The table computes `100 × (B − A) / A` for positive baselines. Missing or different CPU/GPU energy channels suppress the energy delta. Match workload, settings and hardware before interpreting the change.

The static demo has a private browser clock. In Rust replay mode all authorized viewers share the same position, pause state and speed. Terminal pause still freezes just that screen.

### Panel screenshots

| Cockpit · English | Operations · Simplified Chinese |
| --- | --- |
| ![Cockpit · English](docs/views/cockpit.webp) | ![Operations · Simplified Chinese](docs/views/operations.webp) |

| Bench Lab · English | Compact · Simplified Chinese |
| --- | --- |
| ![Bench Lab · English](docs/views/bench.webp) | ![Compact · Simplified Chinese](docs/views/compact.webp) |

The screenshots show the same peak decode frame from the bundled file. [Open the replay demo](https://felixjiashengfu.github.io/ollama-hud/)

## Practical workflows

### Parallel batches and speculative decoding

Choose **one** of these launch commands for a session. The first enables four local model slots. The second also requests experimental N-gram drafts for edits that preserve long spans of the original.

```sh
ollama-hud launch --parallel 4 --open
ollama-hud launch --parallel 4 --speculative --open
```

`launch` starts a separate Ollama on a free loopback port with local models. Use `--ollama-bin PATH` and `--models DIR` to point at an existing installation and its model store. This mode sets `OLLAMA_NO_CLOUD=1` and `OLLAMA_NOPRUNE=1` for the child process. It uses a temporary home, log and server-side flight store. Save reports before Ctrl+C. Your current Ollama and its settings stay in place. Running both can use additional memory. Use `serve` to attach to an existing server.

- **Independent long answers**. In Bench Lab, expand Batch inference, choose Long answers, set the seed and run once at 1. Select **Calibrate parallelism**, then **Apply recommendation** and run the same batch. The page compares wall time and exact answer matches. The previous successful inputs and answer text stay in tab memory for comparison. Even a fixed seed can produce different answers in parallel.
- **Calibration** uses one warmup and 24 synthetic requests. It tests 1, 2 and 4 concurrent requests twice, choosing the smallest width within 10% of the best conservative throughput. The profile shows the lower throughput and higher median first-token time from the two rounds. Check your own workload before choosing. A higher server slot count increases context memory and first-token latency can rise. [Ollama concurrency](https://docs.ollama.com/faq#how-does-ollama-handle-concurrent-requests)
- **Exact repeats**. Opt into `--merge-duplicates` with a nonnegative seed to generate a single answer per byte-identical prompt within one batch. Copied rows report a zero-based `reused_from` and null generation counters. The throughput calculation only counts real generations. Leave it off to sample distinct answers.
- **Local edits**. Try **Local edit** in Test Flight. The layer view retains the latest runner report for compatibility. For this request's evidence, open the draft column of its Flight log row. Missing logs and overlapping tasks can prevent attribution. A measured 0/0 means no proposals, while 0/96 means every proposal was rejected. Use [Research Lab](docs/research-lab.md) for a matched speedup.

<p align="center"><img src="docs/views/drafts-en.png" width="490" alt="Live N-gram draft acceptance and model placement on the M2 Metal backend"></p>

*In this copy task, the runner accepted 113 of 113 proposed tokens. This is a single task’s draft acceptance rate. It does not measure answer accuracy.*

For the CLI, set `OLLAMA_HOST` to the **Ollama** address printed by `launch`, or pass it via `--ollama`. The client defaults to one request at a time. `--parallel` accepts 1–8, independently of the server slot count.

```sh
ollama-hud tune --model qwen2.5:0.5b --ctx 2048 --think off > calibration.json
ollama-hud batch --model qwen2.5:0.5b --input prompts.json --ctx 2048 --parallel 4 --seed 42 > parallel.json
```

### Preload and batch inference

In **Bench Lab → Test Flight**, select a model and context, clear **Cold start** and click **Preload · 10 min** to load the model while you prepare a prompt. Loading costs time and memory. Subsequent requests or memory pressure can change the requested idle period. [Ollama model residency](https://docs.ollama.com/faq#how-do-i-keep-a-model-loaded-in-memory-or-make-it-unload-immediately)

For **multiple questions about the same documents**, expand **Batch inference** and click **Shared text**. Alternatively, separate 1–64 independent prompts with `---` on a line by itself. Place the document before the question and allow enough context for each full prompt and answer. By default, Ollama generates every answer. The HUD displays them in input order and can save the results as JSON, including any thinking text.

The Rust scheduler compares the sum of shared prefix lengths for adjacent prompts in input and lexical order. It switches to lexical order when that increases the sum by at least 128 bytes. By default it sends one request at a time. Actual cache hits depend on Ollama. Long prompts with short answers have the most to gain. If the runner already holds all documents, the difference may be small. This only affects batches submitted here. Other clients, model files and `bench` keep their existing behavior.

The CLI takes a UTF-8 JSON array of strings. The first command below only creates sample data.

```sh
python3 tests/perf_batch.py --print-input > prompts.json
ollama-hud batch --model qwen2.5:0.5b --input prompts.json --ctx 2048 --max-tokens 16 --seed 42 > answers.json
```

Use `--order input` for the baseline. The default is `--order prefix`. Compare from the same starting cache state. A fixed seed helps with comparisons, although results can still vary. See [measurements and reproduction steps](PERF.md#batch-inference). If an upstream request fails, the CLI exits nonzero and writes completed results with `summary.done=false`.

### Measure prompt processing and generation separately

1. Pick a model in the Web generation panel or use `bench`. Keep the prompt, model tag, context, thinking mode and token limit fixed when comparing runs.
2. Use **Sprint** for responsiveness, **Cruise** for a longer generation, **Long input** for prompt processing, and **Code** for a code-generation prompt.
3. Compare the final prefill and decode rates separately from time to first token. Time to first token includes the client's wait and can be influenced by loading, queuing and prompt processing.
4. Repeat the same workload. Compare warm and unload-before-run results in separate groups. Avoid overlapping model requests when comparing energy and report the available power channels.

```sh
ollama run qwen3:4b "Reply with OK."
ollama-hud bench --model qwen3:4b --presets sprint --repeat 3 --think off --json warm.json --csv warm.csv
ollama-hud bench --model qwen3:4b --presets sprint --repeat 3 --think off --cold --json cold.json --csv cold.csv
ollama-hud bench --model qwen3:4b --prompt "Give two practical uses of a ring buffer." --max-tokens 128 --ctx 4096
```

The CLI sends streaming `/api/generate` requests. It starts TTFT at request dispatch and stops at the first nonempty response or thinking chunk. Ollama supplies generation counts and durations in the final stream object. The table reports per-run values. The summary pools successful runs and includes decode mean, P50 and P95. Use a single preset per report for percentiles of a specific workload. Benchmark reports and dashboard flight records are saved separately. `--cold` requests an unload before each run and verifies that the model is absent from `/api/ps`. The operating system can still cache model files. [Ollama Generate API](https://docs.ollama.com/api/generate)

### Investigate a slowdown

| Symptom | What to compare |
| --- | --- |
| First response arrives late, then generation is normal | Check load duration and prefill throughput. A larger prompt or thinking output changes what the initial wait means. |
| Generation becomes slower with the same model and prompt | Compare the CPU/GPU layer split, memory pressure, observed clocks and temperature. Use the same context and generation settings before changing one variable. |
| Context warning or unexpected context usage | Compare the runner context limit with the model's advertised limit and the request's context setting. Long conversations, templates and thinking can add tokens beyond the visible text. |
| Host GPU is missing while Ollama is reachable | If the endpoint is remote, run HUD alongside Ollama or attach to a HUD instance on that machine to see its hardware and runtime logs. |
| Power, placement or cache fields are blank | Confirm the matching driver counter or log field exists. A missing value means the collector lacks a reading for that metric. |

### Observe reasoning and tool-enabled requests

In **Test Flight**, use the same model and prompt for the supported thinking settings. TTFT can mark the first thinking fragment, which may arrive before the first text of the answer. Use the model's default when it requires named thinking levels. To investigate tool use, send an Ollama Chat API request with tools from an external client and observe the runtime telemetry HUD can read. The built-in test panel uses the Generate API for text prompts. [Thinking settings](https://docs.ollama.com/capabilities/thinking) · [Tool calling](https://docs.ollama.com/capabilities/tool-calling)

### Filter and export flight records

In **Flight log**, search by model and filter by request source to compare built-in test flights with requests from other clients. Rows labeled **Estimated** use sampled runner telemetry. Use **Export** to download the current selection as CSV. The CSV uses the same column identifiers in both languages and includes empty cells for unavailable measurements.

### Record, replay and share a run

Use **Record** in the Web toolbar to start sampling and **Stop & export** to download the JSON. From the CLI, start recording at launch and press Ctrl+C for a graceful exit and export. On Unix, the service also flushes the recording on SIGTERM.

```sh
ollama-hud serve --record session.recording.json
ollama-hud replay-info session.recording.json
ollama-hud serve --open --replay session.recording.json --replay-speed 1.5
```

The recorder stops after 7,200 snapshots, about 30 minutes at the default 250 ms broadcast interval. The export endpoint `GET /api/record/export` can download the captured frames while they remain in the current session. A bundle can also include history, flight summaries and runtime metadata. It redacts common username segments in filesystem paths. Inspect exported content for internal hostnames, model names and other identifying data before sharing it. Flights and a replay file serve different purposes. The flight log is a row per captured run, and the replay preserves timestamped telemetry snapshots.

### View the dashboard on a phone

1. Run `ollama-hud serve --open --lan` on the Ollama host and connect both devices to the same trusted network.
2. Open **Phone access** on the host and scan its locally generated QR code. If there are several network adapters, choose the address on your phone's network.
3. When prompted by the host firewall, allow access from the intended private network.

LAN mode listens on all IPv4 interfaces. The scan exchanges the access key for an HttpOnly cookie. A client with the key can use the dashboard's remote actions. Keep the key private and use the listener only on trusted networks because the built-in server uses HTTP. To rotate an access key, stop the process, remove the relevant `.cockpit-key` file, and restart. A legacy key in the working directory takes precedence over the one in the configured data directory.

## Terminal UI

```sh
ollama-hud tui
ollama-hud tui --view drafts
ollama-hud tui --replay demo/demo.json --lang zh --view focus
ollama-hud tui --url http://192.168.1.10:8765 --key ACCESS_KEY
```

The terminal interface can sample locally, replay a file, or attach to an existing HUD server. Pass `--record PATH` when sampling locally to start a capture on launch. Start the server in the machine or network you want to observe. Use `COCKPIT_KEY` when attaching to a LAN server and you prefer to supply the key via the environment.

| Keyboard | Action |
| --- | --- |
| `Tab` | Cycle through Cockpit, Inference, Flight log and Drafts. |
| `l` | Switch between English and Simplified Chinese. |
| `p` or `Space` | Pause or resume the display while collection, replay and recording continue. |
| `↑` / `↓` or `k` / `j` | Scroll flight records. |
| `r` | Stop and save a standalone capture started with `--record <PATH>`, or start another capture to the same path. |
| `q`, `Esc` or Ctrl+C | Exit and save a pending standalone capture. |

## Architecture and data sources

```mermaid
flowchart LR
    O["Ollama API<br/>link and loaded models"] --> S["Rust session state"]
    L["Local runner /slots and /props<br/>server.log"] --> S
    H["GPU, OS and process collectors"] --> S
    S --> F["Flight log and rolling history"]
    S --> R["Replay recording"]
    R --> S
    S --> W["Web and remote TUI<br/>SSE snapshots"]
    S --> T["Standalone terminal UI"]
    S --> P["JSON API and Prometheus"]
    O --> I["Local inventory and capability checks"]
    I --> Q["Research Lab queue"]
    Q --> B["One private engine at a time"]
    B --> M["Slot evidence, clocks and resource samples"]
    M --> J["Local experiment journal"]
    J --> A["Pairing, validation and analysis"]
    A --> U["Web and Desktop Lab"]
```

| Source | Readings | Availability |
| --- | --- | --- |
| Ollama `/api/ps`, `/api/version`, `/api/show`, `/api/tags` | Loaded models, residency, model architecture and metadata | `/api/ps` polls about once per second. Metadata is fetched on connect or when needed and is cached. |
| Local runner `/slots`, `/props` and `server.log` | Request phase, context, live decode, model placement and runtime timings | Depends on local runner discovery, exposed fields and the log's format and permissions. Poll targets are approximately 200 ms for slots and 500 ms for log updates. Each runner reports only its tracked active slot, including when requests run concurrently. |
| NVIDIA `nvidia-smi` | GPU utilization, memory, temperature, power, clocks and other supported fields | Compatible driver and executable on the monitored host. The collector tries queries supported by the installed driver. |
| Apple Silicon `ioreg` and Linux AMD DRM `sysfs` | Apple GPU activity and unified-memory allocation, or AMD utilization, VRAM and exposed sensors | Apple GPUs share system memory. Available readings depend on what IOAccelerator exposes. AMD readings require readable driver files exposed via sysfs. |
| `sysinfo` and platform-specific OS counters | CPU, RAM, swap, Ollama process usage, paging and CPU package power where available | Windows PDH energy meters and Linux powercap RAPL counters are conditional on the hardware, OS and permissions. |

Run HUD on the inference host for its GPU, process, log and runner telemetry. The engine reads the Ollama log and private runner endpoints when the configured Ollama address is loopback. With a remote Ollama address, the model metadata comes from that remote HTTP API and host hardware readings come from the HUD machine.

### Energy and units

For two consecutive valid GPU board-power samples, the added energy is `(P₀ + P₁) / 2 × Δt`, with power in watts and elapsed time in seconds. The collector skips missing samples and intervals longer than ten seconds. CPU energy uses the change in exposed package energy counters. The engine extrapolates a recent reading by at most two seconds when a power sample is available. A request estimate uses the difference between the cumulative readings at the ends of its observation window. These are host-level devices shared by processes, so overlapping requests or background work can contribute to the same reading. Combined W and J represent the available CPU package and GPU board channels, excluding other components and power supply losses. Compare energy efficiency in `tok/J` only across runs with the same measurement coverage. `MiB` and `GiB` use binary units.

## HTTP API and Prometheus

See the [local Research Lab API](docs/research-lab.md#command-line-and-api) and the [task-level evidence rules](docs/draft-telemetry.md). The Lab and extended task history require a loopback client, even on a LAN-enabled HUD. The legacy last-report fields remain available for old consumers. Use the request's own `drafts` object for attribution.

Use the address printed on startup. These routes are served by the Rust engine. LAN clients need an authenticated session.

| Method | Route | Data or action |
| --- | --- | --- |
| GET | `/api/health` | Engine version, platform, uptime, recording state and Ollama reachability. |
| POST | `/api/batch/tune` | Live Rust HUD. Send `model`, optionally `ctx` and `think`. Six NDJSON measurements precede a summary with `profiles` and `recommended`. Calibration and batch generation share a single permit. |
| POST | `/api/batch` | Live Rust HUD only. Send `{"model":"qwen2.5:0.5b","prompts":["one","two"],"max_tokens":128}` with optional `order`, `ctx`, `seed`, `think`, `parallel`, `merge_duplicates`. NDJSON returns one completed result per line with its zero-based `index`, then `done:true` or `error`. Limits are 8 MiB of input and 16 MiB of generated text per batch. Concurrent batches get 429. Disconnect to cancel remaining work. |
| GET | `/api/snapshot` | Current telemetry as JSON. |
| GET | `/api/stream` | Initial snapshot followed by live server-sent events. Live interval defaults to 250 ms. Replay suppresses repeated frames and reports control changes. |
| GET | `/api/replay` | Replay trace of `[offsetMs, decodeTokPerSec]` pairs. The current clock is in `engine.playback` on snapshots. |
| POST | `/api/replay` | JSON with one or more of `paused`, `positionMs` (0 up to but excluding duration), `speed` (0.125–16). Both replay routes return 409 in live mode. |
| GET | `/api/history` | Up to 600 samples at approximately one sample per second in live mode. |
| GET | `/api/flights`, `/api/stats` | Flight records and per-model summaries. |
| POST, DELETE | `/api/flights` | Add a flight record or clear the store. |
| GET | `/api/lan` | LAN pairing information, with pairing URLs and QR code available on loopback. |
| POST | `/api/record/start`, `/api/record/stop` | Start or stop snapshot recording. |
| GET | `/api/record/status`, `/api/record/export` | Inspect progress or export JSON. Concurrent exports return 429 while one is in progress. |
| GET | `/metrics` | Prometheus text exposition. |
| GET, POST | `/ollama/api/tags`, `/ollama/api/ps`, `/ollama/api/generate` | Forwards model lists and generation to Ollama in live mode. Tags and model residency use GET. Generation uses POST. |

```sh
curl -fsS http://127.0.0.1:8765/api/health
curl -fsS http://127.0.0.1:8765/api/snapshot
curl -fsSN http://127.0.0.1:8765/api/stream
```

Prometheus example for a collector running on the same machine as HUD.

```yaml
scrape_configs:
  - job_name: ollama-hud
    scrape_interval: 2s
    static_configs:
      - targets: ["127.0.0.1:8765"]
```

Start with `ollama_hud_decode_tokens_per_second`, `ollama_hud_models_loaded`, `ollama_hud_gpu_memory_used_mib`, and `ollama_hud_gpu_power_watts`. Prometheus's built-in `up` reports scrape success. The separate `ollama_hud_up` follows the Ollama link in the current snapshot, including the recorded link during replay. `ollama_hud_replay` is `1` for recorded telemetry and `0` for live mode. A missing hardware metric can indicate an unavailable counter. [Metric definitions](src/metrics.rs)

To graph decode throughput only for live HUD targets, match the two series by job and instance.

```promql
ollama_hud_decode_tokens_per_second{job="ollama-hud"}
  and on (job, instance)
ollama_hud_replay{job="ollama-hud"} == 0
```

## Configuration and troubleshooting

| CLI | Environment | Default or behavior |
| --- | --- | --- |
| `serve --port` | `COCKPIT_PORT` | Defaults to `8765` and checks up to 19 higher ports. Use `0` for an OS-assigned port. |
| `serve --lan` | `COCKPIT_LAN` | Disabled by default. The default listener is loopback only. |
| `--ollama` | `OLLAMA_HOST` | `127.0.0.1:11434` for live modes. A bare hostname uses HTTP on port 11434. An explicit HTTP or HTTPS URL uses its scheme default when the port is omitted and can include a reverse-proxy path. |
| `--log` | `OLLAMA_LOG` | Auto-detected by OS. Set an explicit readable path when logging is redirected. |
| `serve --data-dir` | `COCKPIT_DATA_DIR` | OS-local app data directory under `ollama-hud`, with working-directory fallback. |
| `serve --push-ms` | — | `250` ms between broadcasts. |
| `serve --ui-file` | — | Override the Web HTML. The server can also use `index.html` from the working directory or the embedded UI. |
| `tui --key` | `COCKPIT_KEY` | Access key for a remote LAN server. |

- **HUD starts, Ollama unavailable**. Check the Ollama service and `/api/version` on the configured endpoint. `/api/health` has separate engine and Ollama status fields.
- **Model shows up only after a request**. `/api/ps` lists resident models. An installed model may have to be loaded first.
- **HTTP metadata works, but placement/caches are missing**. Verify runner discovery and pass `--log` for the correct log file. When Linux sends logs to systemd, inspect with `journalctl -u ollama` and arrange a readable file if you need the HUD log parser.
- **Phone has no connection**. Check that `--lan` is enabled and the printed port and IPv4 address are reachable from the phone. Guest Wi-Fi may isolate clients.
- **Looking for persistent runs**. The Rust server stores live flights in `flights.jsonl` in its data directory. Replay sessions use a separate in-memory store. Browser preferences are stored locally per origin.
- **No GPU or power metric**. Check the collector and drivers on the monitored host. CPU, model and inference information can still be available.

## Development checks

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo build --locked --release
node --test tests/lab.mjs
python tests/audit_lab.py docs/benchmarks/rtx2080-ab.json --with-csv --min-per-group 5
cargo run --locked -- replay-info demo/demo.json
```

| Area | Source |
| --- | --- |
| Per-request evidence | [drafts.rs](src/drafts.rs) · [request.rs](src/request.rs) · [proxy.rs](src/proxy.rs) |
| Research Lab | [Rust scheduler, isolation and analysis](src/lab) · [offline web modules](web/lab) · [matrix runner](tests/run_lab_matrix.py) |
| CLI, serving and terminal UI | [cli.rs](src/cli.rs) · [server.rs](src/server.rs) · [tui.rs](src/tui.rs) |
| Sampling and runtime state | [telemetry](src/telemetry) · [log_parser.rs](src/log_parser.rs) · [state.rs](src/state.rs) |
| Flight log and replay | [storage.rs](src/storage.rs) · [recorder.rs](src/recorder.rs) · [demo.json](demo/demo.json) |
| Timing, energy and integration | [batch.rs](src/batch.rs) · [bench.rs](src/bench.rs) · [energy.rs](src/energy.rs) · [metrics.rs](src/metrics.rs) |
| UI and release checks | [index.html](index.html) · [Guide content](guides.js) · [integration tests](tests/integration.rs) · [CI](.github/workflows/ci.yml) |

[MIT License](LICENSE) © 2026 Jiasheng Fu
