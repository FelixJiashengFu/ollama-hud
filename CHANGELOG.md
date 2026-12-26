# Changelog

## 0.6.0 · Batch planner

[Watch the 84-second walkthrough](https://felixjiashengfu.github.io/ollama-hud/watch/) with English narration, bilingual captions and chapter navigation.

- [Replay three batch sizes](https://felixjiashengfu.github.io/ollama-hud/#planner) from a 24-pair Apple M2 study on the web or in Desktop. CLI archives now include the independent planner audit.
- Add a local Batch planner under Advisor, with an offline `lab --plan` command, latency and quality gates, measured setup costs and a focused A/B retest configuration. [Guide](docs/batch-planner.md)
- Correct zero macOS headroom readings caused by compressed memory. Keep the existing admission reserves and emergency stop conditions.

## 0.5.0

### Inference evidence

- Associate draft counters with one runner generation, task, slot and request. Preserve accepted, proposed and rejected tokens, corroborating sources, terminal state and confidence. Keep the previous runner-level last report readable.
- Combine bounded log intervals, native completion timings and verified, exclusive counter deltas. An unavailable log, a verified zero-proposal request and an all-rejected request have distinct representations.
- Add a Drafts terminal view, batch and benchmark evidence, per-flight details, local task exports, recording/replay support and fixed-cardinality Prometheus gauges.

### Research Lab

- Add local N-gram A/B runs with resource checks, independent engines, warmups, alternating order, recorded pair IDs and a CLI. Include 18 primary workloads, four controlled input sizes and two plain-text formatting controls.
- Include five measured studies for Web and Desktop, an alternate four-request recording, an input sweep, an eight-level edit sweep, a function-signature control and a task-check filter that preserves whole paired groups. The native all-rejected example shows a measured 0% distinctly from no proposals.
- Expose separate counter sources on disagreements. Use verified idle boundaries to identify a batch with zero proposals without distributing a positive total across lanes.
- Add `lab --models` for an existing separate library. Check effective context sizes and use non-mapped loading for compatible native Windows engines.
- Add bilingual linked charts, client timing timelines, per-position and accepted-prefix analyses, quality checks, model and context comparisons, scoped energy estimates, sustained runs, diagnostics, tuning with holdouts, an observational advisor and regression comparisons.
- Add resumable batch journals, favorites, notes, read-only study combinations, legacy timing import and JSON, CSV, HTML, SVG and PNG export.
- Add a filtered pair selector for overlapping scatter points. Keep each measured coordinate unchanged. Test requested values independently from changes to other rows.
- Add independent arithmetic audits, browser and route tests, reproducible study configurations and measured Windows results. See [PERF](PERF.md).

### Compatibility and safeguards

- Preserve the existing cockpit layouts, legacy fields, replay format, command-line workflows and separate Deno fallback. New scheduling APIs require the Rust engine, local access and a compatible installed runtime.
- Keep local model settings unchanged. A Lab run never requests lifecycle changes from a user's existing server. No generated programs are executed on the host.
- Avoid publishing prompt text, model responses and unbounded task identifiers in telemetry. Windows child-process jobs cover isolated engines and long-running GPU samplers.
- Track runner working set within short requests. Protect private log rotation, reject incomplete studies in pooled analyses and pause on terminal shutdown.
- Scope private dashboards to their own Ollama process trees. Report current slot count and unanimous slot flags, retry startup metadata and ignore replies from a replaced runner.
- The v0.4.0 M2 measurements remain historical references.
- Publish downloads for the desktop app and CLI on Windows x64, macOS Apple Silicon and Intel, and Linux x64. Verify them with the same SHA-256 manifest.

## 0.4.0

The previous tagged release added preloading, prefix grouping, parallel calibration, duplicate reuse and a first optional N-gram launch path. Desktop support followed on main. [Previous release](https://github.com/FelixJiashengFu/ollama-hud/releases/tag/v0.4.0)
