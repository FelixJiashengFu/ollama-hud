# HUD performance notes

[Windows data and verification](docs/benchmarks/README.md) · [Full archive](docs/benchmarks/windows-lab-v1.zip) · [Methods](docs/lab-methods.md) · [Older M2 runs](#historical-apple-m2--v040)

## Windows 11 and CUDA · v0.5.0

The best controlled example came from adding unrelated context to the same JSON edit. At a constant **68.75% draft acceptance**, the median of paired wall speedups fell from **2.38× to 1.14×** as the actual prompt grew from 105 to 6,538 tokens. All 48 responses had the same output hash and passed the object, key, type and target-field checks. The output length was 48 tokens. The model, 8,192-token capacity and generation settings stayed fixed. [Inspect each pair](https://felixjiashengfu.github.io/ollama-hud/#prefill) · [JSON](docs/benchmarks/rtx2080-input.json) · [CSV](docs/benchmarks/rtx2080-input.csv)

![Four real input lengths, separate median elapsed times and individual-pair wall and decode ratio ranges](docs/benchmarks/figures/input-cost.svg)

| Input | Cached ON | OFF ms | ON ms | Wall | 95% interval | Decode | ON prefill share | Saved ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 105 | 6 | 736.9 | 308.5 | 2.376× | 2.345–2.415 | 2.801× | 20.1% | 424.9 |
| 860 | 6 | 1,100.9 | 665.2 | 1.658× | 1.642–1.669 | 2.789× | 62.0% | 438.3 |
| 3,322 | 6 | 2,344.2 | 1,870.0 | 1.255× | 1.245–1.262 | 2.786× | 85.3% | 475.5 |
| 6,538 | 6 | 4,166.4 | 3,660.8 | 1.137× | 1.135–1.143 | 2.734× | 91.8% | 501.0 |

The prefill share grew from about 20% to 92% of the ON request. Median time saved still increased from about 425 to 501 ms. A similar absolute saving is a much smaller fraction of a longer request. Each input length uses different synthetic background records, so this is evidence for this fixture family. It does not identify a causal acceptance threshold.

### Machine and protocol

Measurements were made on 20 December 2026 UTC on one Windows 11 Pro x64 machine, Ryzen 9 9950X3D (16 cores, 32 logical processors), 15,475 MiB OS-visible memory, and a single NVIDIA RTX 2080 (8,192 MiB, driver 621.47). Ollama 0.40.21 used its bundled llama-server b1-59b716523. GPU inference was tested on this Windows host. The Apple results below remain a separate historical series.

The main study used Qwen3 8B Q4_K_M, 2,048 context, up to 128 output tokens, temperature 0, seed 42, top-k 20, top-p 0.95, min-p 0, repeat penalty 1, batch 512, f16 KV, one slot, the installed chat template with thinking requested off and step tracing enabled. The two arms alternate OFF/ON then ON/OFF each round. Each arm uses a new private engine and two warmups outside timing. The same ordered task block runs in each arm. The first task rotates by round. No deliberate prompt priming was used. We compared actual prefix hits, slot size, sampling and layer placement. The server reported N-gram initialization and slot state. Default N-gram controls were lookup 12, maximum draft 48 and one hit. The paired unit is one request on each arm in the same round and configuration.

Elapsed time starts at client dispatch and stops at the final streaming event. TTFT is time to first nonempty streamed text. Request-level loading is included. Preloading, warmup, optional prefix priming, validation and post-request meter collection are outside the window. Decode rate uses backend time. A request with zero proposals is timed as usual but has no defined acceptance. An unverified request cannot supply a paired speedup. A timed pair can lack per-request draft evidence.

### Main study · 18 workloads

[Open the interactive scatter](https://felixjiashengfu.github.io/ollama-hud/#research) · [216 requests and analysis](docs/benchmarks/rtx2080-ab.json) · [Request CSV](docs/benchmarks/rtx2080-ab.csv)

The OFF and ON columns are medians of each arm. Wall is median(OFFᵢ / ONᵢ). Decode is median(ON tok/sᵢ / OFF tok/sᵢ). TTFT change is ON − OFF in milliseconds. Acceptance pools accepted and proposed tokens. The last column counts **answers**, including both arms, against a task validator or explicit constraints. A capped answer can match the other arm byte for byte.

| Workload | Accepted / proposed | Acceptance | OFF ms | ON ms | Wall | 95% interval | Decode | Δ TTFT | Checks |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Exact copy | 264 / 1,920 | 13.75% | 1,968 | 1,665 | 1.179× | 0.493–1.425 | 1.194× | +1.2 | 0/12 pass · 12 capped |
| Change one number | 234 / 1,662 | 14.08% | 1,959 | 1,661 | 1.177× | 1.108–1.200 | 1.214× | -0.5 | 0/12 pass · 12 capped |
| Spelling correction | 120 / 576 | 20.83% | 742 | 531 | 1.395× | 1.233–1.405 | 1.447× | -0.2 | 12/12 pass |
| Code refactor | 0 / 0 | N/A | 185 | 164 | 1.127× | 0.996–2.314 | 1.001× | -20.6 | Unassessed |
| JSON edit | 198 / 288 | 68.75% | 746 | 300 | 2.498× | 2.414–3.283 | 2.814× | -12.8 | 12/12 pass |
| Markdown edit | 126 / 576 | 21.88% | 745 | 522 | 1.440× | 1.368–2.183 | 1.486× | -0.3 | 12/12 pass |
| Summary | 0 / 0 | N/A | 572 | 574 | 0.993× | 0.984–1.724 | 1.003× | +0.3 | 12/12 constraints |
| Translation | 0 / 0 | N/A | 467 | 457 | 1.019× | 0.558–1.966 | 0.991× | +14.0 | 12/12 constraints |
| Science writing | 0 / 0 | N/A | 1,168 | 1,172 | 0.994× | 0.989–1.007 | 0.993× | -0.8 | 12/12 constraints |
| Free generation | 0 / 0 | N/A | 1,919 | 1,842 | 1.035× | 0.991–1.105 | 0.994× | -27.5 | 0/12 constraints · 12 capped |
| Edit 0% | 0 / 0 | N/A | 1,907 | 1,918 | 0.993× | 0.990–1.408 | 0.992× | -0.7 | 0/12 pass · 12 capped |
| Edit 5% | 642 / 642 | 100.00% | 1,901 | 522 | 3.648× | 1.218–3.861 | 4.311× | +1.7 | 0/12 pass · 12 capped |
| Edit 10% | 0 / 0 | N/A | 1,994 | 1,912 | 1.041× | 0.997–1.363 | 0.995× | +0.0 | 0/12 pass · 12 capped |
| Edit 20% | 0 / 0 | N/A | 1,901 | 1,917 | 0.991× | 0.988–0.996 | 0.991× | +0.1 | 0/12 pass · 12 capped |
| Edit 40% | 0 / 0 | N/A | 1,904 | 1,912 | 0.996× | 0.990–1.117 | 0.996× | +0.4 | 0/12 pass · 12 capped |
| Edit 60% | 0 / 0 | N/A | 1,903 | 1,923 | 0.990× | 0.948–0.994 | 0.990× | +0.0 | 0/12 pass · 12 capped |
| Edit 80% | 0 / 0 | N/A | 1,903 | 1,923 | 0.990× | 0.940–1.107 | 0.994× | +0.8 | 0/12 pass · 12 capped |
| Edit 100% | 0 / 0 | N/A | 1,903 | 1,910 | 0.996× | 0.990–1.001 | 0.996× | -0.5 | 0/12 pass · 12 capped |

![All paired speedups, observed range and acceptance by workload](docs/benchmarks/figures/paired-workloads.svg)

- All 108 pairs in this study had identical answer hashes. 36 pairs proposed draft tokens and 72 proposed none. Weighted acceptance was 1,584/5,664 = 27.97%. The arithmetic mean over requests with proposals was 39.88%. The JSON median of individual ratios was 2.498× and its ratio of median times was 2.483×.
- Only JSON, Markdown and spelling correction passed task-specific checks on every answer at the 128-token cap. The code validator initially left the 8B answer unassessed. A separate synthetic check reproduced the same output hash for a bare return statement. It lacked the required function definition. The revised validator flags this format failure without invoking Python. The original study retains the original validator output.
- Requested edit percentage is the fraction of 20 rows to change. An edit of 5% accepted 642/642 proposed tokens, but the responses were truncated. Excluding this one failed task left 942/5,022 accepted for both matched 4B and 8B. The full 4B pooled rate of 18.76% and full 8B rate of 27.97% hide that sensitivity.
- With six independent, identically distributed observations the exact two-sided sign-test interval for a median uses the observed minimum and maximum. It is conservative. Repeating one prompt on one machine does not sample a population of tasks, and background load or serial dependence can invalidate the nominal coverage. We do not fit a break-even threshold across workloads. No active policy depends on a universal acceptance cutoff.

### Across models

The comparable Qwen3 Q4_K_M series shares a template digest prefix of `ae370d88`. The moving `qwen3:4b` alias on this machine selected a different, fixed-thinking template. All 216 of those requests reached the cap. They are in `ab-4b-thinking` and do not substitute for the matched model.

| Model | Digest prefix | Quantization | GB | GPU layers | Peak VRAM | Peak runner RSS | Least free RAM | Peak °C |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `qwen2.5:0.5b` | a8b0c5157701 | Q4_K_M | 0.398 | 25/25 | 2,080 | 639 | 3,084 | 58.7 |
| `qwen3:0.6b` | 7df6b6e09427 | Q4_K_M | 0.523 | 29/29 | 2,341 | 670 | 2,455 | 61.0 |
| `qwen3:0.6b-q8_0` | f6358994266d | Q8_0 | 0.832 | 29/29 | 2,553 | 1,064 | 3,440 | 59.6 |
| `qwen3:4b-q4_K_M` | 2bfd38a7daaf | Q4_K_M | 2.621 | 37/37 | 4,581 | 909 | 1,683 | 65.8 |
| `qwen3:4b-q8_0` | 6461746fd6b5 | Q8_0 | 4.369 | 37/37 | 6,278 | 991 | 1,661 | 61.8 |
| `qwen3:8b` | 500a1f067a9f | Q4_K_M | 5.225 | 37/37 | 6,769 | 1,017 | 3,043 | 66.0 |
| `ornith-1.5:9b` | e5df7dcdd8a2 | Q4_K_M | 6.551 | 33/33 | 7,555 | 1,294 | 4,795 | 62.6 |
| `gemma4:12b-it-qat` | 38044be4f923 | Q4_0 | 7.151 | 38/49 | 7,621 | 2,965 | 3,086 | 59.7 |

Sizes from the model inventory are decimal GB. VRAM, working set and available memory are MiB. VRAM includes other programs. The process working set, device peak and allocated buffers have different scopes and cannot be summed. Layer counts are from the first recorded load. The full JSON includes each load.

| Task | 0.6B Q4 | 4B Q4 | 8B Q4 | 4B Q8 | Ornith 9B | Gemma 12B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Spelling correction | 1.223× | 1.368× | 1.395× | 1.473× | 1.251× | 1.196× |
| Markdown edit | 1.253× | 1.404× | 1.440× | 1.512× | 1.360× | 1.189× |
| JSON edit | 2.211× † | 2.341× | 2.498× | 2.592× | 2.165× | 1.914× |
| Exact copy | 1.008× † | 1.125× † | 1.179× † | 1.203× † | 4.417× † | 3.418× † |
| Change one number | 1.016× † | 1.176× † | 1.177× † | 1.266× † | 2.978× † | 2.633× † |
| Free generation | 0.981× † | 0.995× † | 1.035× † | 0.992× † | 0.986× † | 1.003× † |

† Timing only or equivalent task completion unconfirmed. The free task asks for 300 words. The copy and edit controls ask for all 12 rows. Six pairs per cell except Ornith (three). The 0.6B code job encountered 12 repeat-limit errors. Its JSON speedup was 2.211× but every field-level validation failed.

![Measured acceptance and speedup per pair, faceted by three matched Qwen3 sizes](docs/benchmarks/figures/acceptance-by-size.svg)

- At the same 20.83% spelling-correction acceptance, the 0.6B, 4B and 8B speedups were 1.223×, 1.368× and 1.395×. For Markdown at 21.875% they were 1.253×, 1.404× and 1.440×. The 4B and 8B ranges overlap. Model size alone does not establish a speed ranking.
- The 4B Q8 and Q4 JSON experiments passed all field checks and had the same 68.75% acceptance. Q8 had a larger relative speedup and a longer absolute request time. Quantization can also change the answer path.
- Gemma 4 12B QAT used 38 of 49 layers on CUDA. It reported 5,304.93 MiB CUDA weights, 2,120.24 MiB host weights, 512 MiB total KV and 155.18 MiB in the reported core compute buffers. The initial 1,024-token request yielded a 2,048-token slot, so those 15 pairs were excluded. The fresh 2,048 run verified 36/36 pairs.
- Ornith 1.5 9B exposed a checkpoint discrepancy. In the three-round study, 12 ON requests lacked agreed counts. For one JSON request the [task report](tests/fixtures/ollama-0.40.21-ornith.json) said 34/48 but runner statistics changed from 104/192 to 139/240, i.e. 35/48. Neither value is substituted into the acceptance plot. Timings with verified controls are reported separately.
- On the historical Qwen2.5 0.5B Q4_K_M task definitions, the new six-pair CUDA run gave 3.469× on copy (678/678), 2.534× on editing (624/906) and 0.978× on free writing (no proposals). These are prefix timings at 128 tokens. The earlier M2 tests below used another version of Ollama and a different device.

#### Original benchmark scripts on this Windows host

| Comparison | Rounds | First ms | Second ms | Median paired ratio | Same text |
| --- | ---: | ---: | ---: | ---: | ---: |
| Shared prefix · input vs grouped | 5 | 687.00 | 687.00 | 1.294× | 45 / 45 |
| Separate inputs · input vs grouped | 5 | 500.00 | 500.00 | 1.000× | 45 / 45 |
| Four requests · serial vs parallel | 5 | 1,100.98 | 454.86 | 2.418× | 0 / 20 |
| Repeated requests · full vs merged | 5 | 1,091.54 | 553.99 | 1.966× | 20 / 20 |
| Initial endpoints · Exact copy | 5 | 371.16 | 112.63 | 3.265× | 5 / 5 |
| Initial endpoints · Change one number | 5 | 370.33 | 143.15 | 2.626× | 5 / 5 |
| Initial endpoints · Free generation | 5 | 368.40 | 371.26 | 1.005× | 0 / 5 |
| Verified OFF vs ON · Exact copy | 5 | 368.83 | 109.91 | 3.270× | 5 / 5 |
| Verified OFF vs ON · Change one number | 5 | 377.07 | 141.85 | 2.658× | 5 / 5 |
| Verified OFF vs ON · Free generation | 5 | 371.41 | 366.47 | 0.999× | 5 / 5 |

Five alternating rounds per task on Qwen2.5 0.5B Q4_K_M. The first four rows time CLI processes on a dedicated Ollama instance. Prefix jobs contain nine requests per arm, parallel and duplicate jobs four. Merging reuses two duplicate results. The speculation rows use the original two-server script with a 128-token limit and no draft attribution. They are separate from the six-round Lab controls. Read the legacy JSON and CSV files under the supplement directory for every elapsed time.

The shared-prefix runs reused 8,088 vs 11,103 tokens per batch. Both elapsed medians were 687 ms, even though the median paired gain was 1.294×. Four-way parallel generation changed all 20 answers at the default model temperature with a fixed seed. Duplicate reuse preserved all 20. The first two-service harness misread an absent slots array as zero and each HUD saw both runners. Treat its initial endpoint times as descriptive. The verified repetition checks both endpoints and the actual slot flags before and after the timed calls.

The dual-service regression check reproduced two shared runners before the fix. Each dashboard saw only its own runner after the fix. Both endpoints reported the same digest, one slot each, a 2,048-token context and opposite speculation flags before and after the five-round test. The separate proxy copy on the enabled endpoint reported 113/113. The disabled endpoint had no task report. This verifies ownership only for a private launch. Attaching to an existing service retains the conservative host-wide scan.

#### Rechecking the 9B counters with per-step logging disabled

| Task | Task log | Metrics delta | Statistics delta | Status | Accepted (%) |
| --- | ---: | ---: | ---: | ---: | ---: |
| copy | 114 / 114 | 114 / 114 | 114 / 114 | measured | 100.00% |
| edit | 103 / 149 | 103 / 149 | 104 / 149 | ambiguous | N/A |
| free | N/A | 0 / 0 | 0 / 0 | measured | N/A |
| correction | 20 / 96 | 20 / 96 | 22 / 96 | ambiguous | N/A |
| json | 34 / 48 | 34 / 48 | 35 / 48 | ambiguous | N/A |
| markdown | 22 / 96 | 22 / 96 | 24 / 96 | ambiguous | N/A |

Each count is accepted / proposed for one ON request. Three additional rounds produced the same counts and matched prompt and output hashes at each task. One had per-step logs enabled and two disabled. Four of six tasks showed disagreement in each round. The discrepancy persisted without detailed logging. The root cause is undetermined. Zero proposals have no acceptance percentage.

### Context, output caps and parallelism

An 87-token correction prompt used 135 occupied slot tokens in the 8B sweep. As configured capacity rose from 512 to 8,192 tokens, observed KV allocation rose from 72 to 1,152 MiB. Short-prompt TTFT stayed near 60 ms. The 0.6B sweep covered 512, 1,024, 2,048, 4,096, 8,192, 16,384 and 32,768. At its largest setting the reported KV allocation was 3,584 MiB. These are allocations, with no measurement of occupied KV bytes. An independent 8B study at 512, 2,048 and 8,192 had matching 20.83% correction acceptance and median wall speedups of 1.392×, 1.391× and 1.381× respectively, three rounds per setting. Contrast this with the actual input-length study above.

| Model | Task | Cap | ON output | Accepted / proposed | Rate | Speedup | Checks |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| qwen3:8b | Exact copy | 128 | 128 | 264 / 1,920 | 13.75% | 1.179× | 0/12 pass · 12 capped |
| qwen3:8b | Change one number | 128 | 128 | 234 / 1,662 | 14.08% | 1.177× | 0/12 pass · 12 capped |
| qwen3:8b | Free generation | 128 | 128 | 0 / 0 | N/A | 1.035× | 0/12 constraints · 12 capped |
| qwen3:8b | Exact copy | 256 | 252 | 582 / 4,518 | 12.88% | 1.264× | 0/12 pass |
| qwen3:8b | Change one number | 256 | 252 | 552 / 4,248 | 12.99% | 1.249× | 0/12 pass |
| qwen3:8b | Free generation | 256 | 256 | 0 / 0 | N/A | 0.996× | 0/12 constraints · 12 capped |
| qwen3:8b | Exact copy | 512 | 252 | 582 / 4,944 | 11.77% | 1.244× | 0/12 pass |
| qwen3:8b | Change one number | 512 | 252 | 552 / 4,536 | 12.17% | 1.233× | 0/12 pass |
| qwen3:8b | Free generation | 512 | 487 | 0 / 0 | N/A | 0.994× | 0/12 constraints |
| qwen3:0.6b | Exact copy | 512 | 252 | 582 / 4,944 | 11.77% | 1.027× | 0/12 pass |
| qwen3:0.6b | Change one number | 512 | 252 | 552 / 4,536 | 12.17% | 1.041× | 0/12 pass |
| qwen3:4b-q4_K_M | Exact copy | 512 | 252 | 582 / 4,944 | 11.77% | 1.206× | 0/12 pass |
| qwen3:4b-q4_K_M | Change one number | 512 | 252 | 552 / 4,536 | 12.17% | 1.201× | 0/12 pass |

The 256- and 512-token copies and edits from the original 8B prompts ended at 252 tokens. The output hash in all 48 cases matched the expected text with two trailing spaces before each of 11 line breaks. This accounts for all 22 extra characters. The target digit changed correctly but strict equality still failed. Changing the cap also changed the number proposed despite identical output. The optional plain-text controls retain the original validator. The 512-token free task ended at 487 tokens and 372 whitespace-delimited words, missing its 300-word requirement.

#### Same exact validator, different formatting instruction

At 512 output tokens, the 8B original copy/edit prompts failed 24/24 exact checks. Asking for plain text, LF separators and no trailing spaces gave **24/24 correct answers**, with median drafting speedups of **5.809×** on copy and **4.873×** on editing. Verified output length changed from 252 to 241 tokens. These ratios compare each prompt with its own drafting-off baseline. Both the input and the output sequence changed, so they cannot establish an isolated causal effect of spaces. [Explore the 24 paired requests](https://felixjiashengfu.github.io/ollama-hud/#format).

![Plain-text formatting, exact task checks, weighted acceptance and measured paired wall ratios](docs/benchmarks/figures/format-control.svg)

| Study | Task | Accepted / proposed | Rate | OFF ms | ON ms | Wall | 95% interval | Padding only | Checks |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| format-06b | Exact copy | 582 / 4,944 | 11.77% | 806.3 | 782.9 | 1.030× | 1.02–1.06 | 12 | 0/12 pass |
| format-06b | Plain-text copy | 348 / 4,692 | 7.42% | 648.4 | 743.3 | 0.875× | 0.72–0.95 | 0 | 0/12 pass |
| format-06b | Change one number | 552 / 4,536 | 12.17% | 807.6 | 783.4 | 1.031× | 1.01–1.03 | 12 | 0/12 pass |
| format-06b | Plain-text edit | 342 / 4,404 | 7.77% | 647.9 | 726.1 | 0.890× | 0.88–0.90 | 0 | 0/12 pass |
| format-4b | Exact copy | 582 / 4,944 | 11.77% | 2,328.8 | 1,921.3 | 1.213× | 1.20–1.22 | 12 | 0/12 pass |
| format-4b | Plain-text copy | 1,338 / 1,554 | 86.10% | 2,239.2 | 404.8 | 5.537× | 5.52–5.59 | 0 | 12/12 pass |
| format-4b | Change one number | 552 / 4,536 | 12.17% | 2,325.7 | 1,937.0 | 1.201× | 1.20–1.20 | 12 | 0/12 pass |
| format-4b | Plain-text edit | 347 / 4,424 | 7.84% | 1,776.0 | 1,683.1 | 1.056× | 1.04–1.06 | 0 | 0/12 pass |
| format-8b | Exact copy | 582 / 4,944 | 11.77% | 3,719.9 | 2,995.5 | 1.245× | 1.24–1.25 | 12 | 0/12 pass |
| format-8b | Plain-text copy | 1,338 / 1,554 | 86.10% | 3,590.8 | 618.4 | 5.809× | 5.75–5.82 | 0 | 12/12 pass |
| format-8b | Change one number | 552 / 4,536 | 12.17% | 3,730.3 | 3,022.2 | 1.234× | 1.22–1.26 | 12 | 0/12 pass |
| format-8b | Plain-text edit | 1,290 / 1,728 | 74.65% | 3,582.2 | 733.6 | 4.873× | 4.78–4.93 | 0 | 12/12 pass |

#### Function signature checks

| Study | Prompt | Answers | Missing definition | Tests run | Pass / run | Task checks | Accepted / proposed | Wall |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ab-8b | Code refactor | 12 | N/A | 0 | N/A | Unassessed | 0 / 0 | 1.127× |
| code-8b-recheck | Code refactor | 12 | 12 | 0 | N/A | 0/12 pass | 0 / 0 | 1.206× |
| code-format | Code refactor | 12 | 12 | 0 | N/A | 0/12 pass | 0 / 0 | 0.999× |
| code-format | Explicit signature | 12 | 0 | 96 | 96 / 96 | 12/12 pass | 0 / 0 | 0.996× |

The initial 8B code task produced the hash of a return statement without the function. The old result remains unassessed. A new run explicitly applies the missing-definition rule. The alternate prompt requests the same signature. Only the supported two-line arithmetic subset can reach the eight fixed input cases. The host never executes generated programs. A missing function runs zero cases.

#### When a cache hit has to be prepared

| Study | Arm | Requests | Cached tokens | Prep ms | First text ms | Request ms | Prep + first ms | Prep + request ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| cache-cold | OFF | 6 | 3 | 0.0 | 140.6 | 2,108.6 | 140.6 | 2,108.6 |
| cache-cold | ON | 6 | 3 | 0.0 | 112.0 | 2,098.1 | 112.0 | 2,098.1 |
| cache-warm | OFF | 6 | 192 | 159.0 | 20.3 | 1,990.2 | 179.2 | 2,148.2 |
| cache-warm | ON | 6 | 192 | 163.4 | 20.6 | 2,003.5 | 200.2 | 2,182.5 |

These are separate 8B studies of the 5% edit fixture. At the start of a fresh arm without explicit priming, the common template reused 3 tokens. Priming the same prompt increased reuse to 192. On the drafting arm, median time to first text decreased from 112 to 21 ms, or about 200 ms when charging preparation. Totals use the median of the per-request sums. None of these ON requests proposed a draft. All 24 hashes match the target with two extra spaces before each of 19 line breaks. The earlier minimum-edit alignment incorrectly counted the value change as missing. The strict text verdict still fails. Later recordings also count correct values by row.

The separate line-check run kept the original 5% value task and the three-token cached prefix. All 12 original answers changed the correct value but added 38 spaces in total per answer. The row checker correctly flagged 18 other rows. The explicit LF prompt passed 12/12 checks. Its six paired wall ratios had a median of 4.021× and 714/864 proposed tokens were accepted.

#### Varying the requested edit fraction

[Explore all 48 plain-text pairs](https://felixjiashengfu.github.io/ollama-hud/#edits). All 96 answers contained 140 tokens and matched the full text. At 20% edits the model accepted 98/144 drafts per request, giving 2.612× median speedup. At 60% it accepted 44/48 for 1.389×. Acceptance rose from 68.06% to 91.67% while the number accepted fell by more than half. These fixed rows do not establish a universal threshold.

![Per-request accepted and proposed tokens beside acceptance and the observed paired ratios for eight edit fractions](docs/benchmarks/figures/controlled-edits.svg)

The [native rejection run](https://felixjiashengfu.github.io/ollama-hud/#rejected) gives a measured 0% rather than an absent denominator. Across 48 ON requests, 1,602 verification steps checked 18,252 draft tokens and accepted none. Every pair was slower. Total measured time increased from 99.57 to 126.29 seconds. All 96 outputs failed on trailing whitespace. The response counters, task logs, metrics and cumulative statistics agree. This direct-server run used a different template and controls from the Ollama series.

| Rows changed | 128 accepted / proposed | Wall | Checks | 256 accepted / proposed | Wall | Checks | Direct 256 accepted / proposed | Wall | Checks | Plain text 256 accepted / proposed | Wall | Checks |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0% | 0 / 0 | 0.993× | 0/12 pass · 12 capped | 625 / 720 | 4.964× | 10/12 pass | 0 / 3,360 | 0.742× | 0/12 pass | 750 / 864 | 4.973× | 12/12 pass |
| 5% | 642 / 642 | 3.648× | 0/12 pass · 12 capped | 595 / 720 | 4.129× | 10/12 pass | 0 / 3,132 | 0.755× | 0/12 pass | 714 / 864 | 4.130× | 12/12 pass |
| 10% | 0 / 0 | 1.041× | 0/12 pass · 12 capped | 0 / 0 | 0.996× | 0/12 pass | 0 / 2,940 | 0.764× | 0/12 pass | 672 / 864 | 3.458× | 12/12 pass |
| 20% | 0 / 0 | 0.991× | 0/12 pass · 12 capped | 0 / 0 | 0.995× | 0/12 pass | 0 / 2,556 | 0.780× | 0/12 pass | 588 / 864 | 2.612× | 12/12 pass |
| 40% | 0 / 0 | 0.996× | 0/12 pass · 12 capped | 0 / 0 | 0.995× | 0/12 pass | 0 / 1,824 | 0.812× | 0/12 pass | 426 / 576 | 1.805× | 12/12 pass |
| 60% | 0 / 0 | 0.990× | 0/12 pass · 12 capped | 0 / 0 | 0.995× | 0/12 pass | 0 / 1,500 | 0.836× | 0/12 pass | 264 / 288 | 1.389× | 12/12 pass |
| 80% | 0 / 0 | 0.990× | 0/12 pass · 12 capped | 0 / 0 | 0.994× | 0/12 pass | 0 / 1,500 | 0.836× | 0/12 pass | 96 / 288 | 1.098× | 12/12 pass |
| 100% | 0 / 0 | 0.996× | 0/12 pass · 12 capped | 0 / 0 | 0.996× | 0/12 pass | 0 / 1,440 | 0.836× | 0/12 pass | 0 / 0 | 0.997× | 12/12 pass |

Each task changes the first specified fraction of 20 colored rows. The direct server uses a different chat template, a six-token match and a 16-token draft maximum. Compare only matched settings within the same backend.

#### Fixed native engine and 16-token draft cap

| Study | Lookup | Pairs | Exact | Counter coverage | Accepted / proposed | Rate | No drafts | All rejected | Slower | Median ratio | Total OFF s | Total ON s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| edit-direct | 6 | 48 | 0/96 | 48/48 | 0 / 18,252 | 0.00% | 0 | 48 | 48 | 0.797× | 99.57 | 126.29 |
| edit-direct-12 | 12 | 48 | 0/96 | 48/48 | 0 / 0 | N/A | 48 | 0 | 35 | 0.995× | 99.91 | 100.34 |
| plain-direct | 6 | 48 | 96/96 | 48/48 | 3,552 / 13,140 | 27.03% | 0 | 6 | 14 | 1.529× | 100.17 | 71.99 |
| plain-direct-12 | 12 | 48 | 96/96 | 48/48 | 3,384 / 3,648 | 92.76% | 6 | 0 | 6 | 2.116× | 100.31 | 56.29 |

The direct trials cross the original prompts (edit) and explicit line endings (plain) with two matching lengths. All keep a 16-token draft ceiling, one required hit, 2,048 context, 256 output cap and six paired repeats at each of eight edit fractions. Each file records its own controls. The aggregate medians summarize a fixed mix of tasks.

For the original tasks, increasing the matching length from 6 to 12 removed all 18,252 rejected proposals. The median paired wall ratio changed from 0.797× to 0.995×. The corresponding 96 answer hashes matched across the two studies and all still failed on line padding. Avoiding wasted verification did not repair the output.

With the plain-text prompts all 192 native answers passed. At matching length 6, 60% edits gave 1.153× with a six-pair observed range of 1.129–1.161×. At 80%, the ratio was 0.884× (0.876–0.890×). Both endpoints had 220 input and 140 output tokens. For this series, the change of direction lies between adjacent tested edit fractions. No precise crossing or acceptance threshold follows. The 10% and 20% runs also had slower outliers that precluded recommendations.

At matching length 12, both 20% and 80% edits accepted all proposals. That meant 96/96 and 16/16 tokens per ON request respectively, giving 2.514× and 1.108×. A perfect rate alone cannot tell you how much work was saved.

![Native lookup controls, paired ratio ranges and the actual counts](docs/benchmarks/figures/native-matches.svg)

#### Parallel batches and speculative decoding

| Native 8B task | Slots | Paired batches | OFF tok/s | ON tok/s | Batch speedup | ON TTFT ms | Answers |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Exact copy | 1 | 6 | 65.8 | 79.0 | 1.203× | 136.0 | 0/12 pass · 12 capped |
| Exact copy | 2 | 6 | 114.0 | 107.8 | 0.945× | 302.0 | 0/24 pass · 24 capped |
| Change one number | 1 | 6 | 65.8 | 78.7 | 1.197× | 138.9 | 0/12 pass · 12 capped |
| Change one number | 2 | 6 | 113.6 | 109.1 | 0.960× | 281.9 | 0/24 pass · 24 capped |
| JSON edit | 1 | 6 | 66.3 | 163.5 | 2.466× | 55.3 | 12/12 pass |
| JSON edit | 2 | 6 | 119.3 | 248.1 | 2.075× | 95.0 | 24/24 pass |
| Markdown edit | 1 | 6 | 66.9 | 95.9 | 1.432× | 55.3 | 12/12 pass |
| Markdown edit | 2 | 6 | 119.3 | 154.5 | 1.295× | 96.9 | 24/24 pass |
| Free generation | 1 | 6 | 70.4 | 69.8 | 0.991× | 30.4 | 0/12 constraints · 12 capped |
| Free generation | 2 | 6 | 131.0 | 130.3 | 0.996× | 43.8 | 0/24 constraints · 24 capped |

The native controls use the same direct prompt template and 12/48 N-gram settings. Reported throughput is total generated tokens divided by batch time. The batch ratio uses the two elapsed times for a matched round. Two lanes within one batch are dependent. The earlier double-slot data in `parallel-direct` retain six unknown free-writing counts. Newer runs can prove zero across an otherwise exclusive batch only when every slot turns over once, both endpoints are idle, prediction totals match, and exercised counters show no new proposals, acceptances or verification steps. A positive total is never split between slots. No request-level joules are assigned to parallel lanes.

With custom native controls (match 6, draft maximum 16), Markdown reached 2.211×. One measured request accepted 32 of 48 proposed tokens and emitted 49, giving 66.67% acceptance and 65.31% contribution. Native response-token counts, cache accounting and end conditions must agree. The Ollama proxy keeps contribution unavailable when those checks are impossible.

#### Two simultaneous requests through Ollama

| Ollama 8B task | Paired batches | OFF tok/s | ON tok/s | Batch speedup | Ambiguous ON counts | Confirmed zero ON |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| copy | 3 | 112.4 | 91.3 | 0.814× | 6 | 0 |
| edit | 3 | 110.6 | 101.3 | 0.910× | 6 | 0 |
| free | 3 | 128.3 | 128.3 | 0.993× | 0 | 6 |

The separate `parallel` study verified all 36 timed requests. The 18 lane pairs form only nine independent scheduling rounds. Twelve ON requests lacked a reliable slot identity. Six free-generation requests had a verified zero batch increment. The matrix driver returned a review status because the count coverage is partial. Every output reached 128 tokens. No completed-task benefit can be established from this run. Native and Ollama prompts use different templates.

### Tuning, advisor and regression

Each candidate gets up to two initial batches. The selected challenger receives new alternating validation runs against the original configuration. The table gives median scores on the held-out batches. Gains are oriented so that a larger ratio is favorable. Search profiles that fail output checks, conflict with the measured controls or leave a requested change ineffective cannot win. A cache preparation request is separately recorded. A warm prefix is useful only if it is available to the application. See [objectives and gates](docs/lab-methods.md#recommendation-and-tuning).

| Archive ID | Objective | Challenger | Default | Candidate | Unit | Wins | Paired gain | Confirmed |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| tune-8b | latency | speculative=true | 739.691 | 530.198 | ms | 3/3 | 1.388× | Yes |
| tune-06b | latency | speculative=true | 165.309 | 134.788 | ms | 3/3 | 1.225× | Yes |
| tune-ttft | ttft | cache=warm | 17.586 | 9.022 | ms | 5/6 | 1.922× | No |
| tune-memory | memory | N/A | N/A | N/A | MiB | 0/0 | N/A | No |
| tune-throughput | throughput | parallel=2 | 293.992 | 415.851 | tok/s | 6/6 | 1.413× | Yes |
| tune-balanced | balanced | N/A | N/A | N/A | tok/s | 0/0 | N/A | No |
| tune-direct | latency | ngram_m=16, speculative=true | 159.572 | 118.780 | ms | 3/3 | 1.347× | Yes |
| tune-memory-fast-rss | memory | batch=256 | 626.723 | 620.727 | MiB | 3/3 | 1.010× | No |
| tune-balanced-fast-rss | balanced | contexts=[1024] | 297.269 | 298.794 | tok/s | 2/3 | 1.009× | No |
| tune-confirm | latency | speculative=true | 790.390 | 623.646 | ms | 6/6 | 1.304× | Yes |
| tune-energy | energy | speculative=true | 0.307 | 0.852 | tok/J | 6/6 | 2.844× | Yes |
| tune-memory-final | memory | batch=256 | 626.820 | 620.887 | MiB | 3/3 | 1.009× | No |
| tune-balanced-final | balanced | batch=256 | 298.944 | 295.917 | tok/s | 1/3 | 0.986× | No |

Two new 8B searches each held out six paired validation rounds. In both, only speculation changed in the selected profile. Correction latency fell from 790.39 to 623.65 ms (median paired gain 1.304×, 95% interval 1.179–1.617×). JSON editing went from 0.307 to 0.852 tokens per board joule (median paired gain 2.844×, interval 1.995–3.551×). All six rounds improved in each study. These are separate objectives and workloads. A ratio of the displayed medians need not equal the median paired gain.

These settings appeared in verified search requests. Observed values are sets across different models and trials. Use the matching record for per-profile evidence. The automatic GPU and thread values are −1 and 0. Cache counts and remaining residency seconds are observations of behavior.

| Setting | Requested | Evidence field | Observed |
| --- | ---: | ---: | ---: |
| ctx | 1024 · 2048 | observed.slot_context | 1024 · 2048 |
| batch | 256 · 512 | observed.n_batch | 256 · 512 |
| parallel | 1 · 2 | observed.n_slots | 1 · 2 |
| gpu_layers | -1 · 26 | offloaded_layers | 26 · 29 · 37 |
| threads | 0 · 4 | observed.n_threads | 16 · 4 |
| kv | f16 · q8_0 | observed.kv_types | f16 · q8_0 |
| flash | auto · on | observed.flash | on |
| speculative | OFF · ON | observed.ngram_initialized | OFF · ON |
| ngram_n | 12 · 6 | observed.ngram_n | 12 · 6 |
| ngram_m | 16 · 48 | observed.ngram_m | 16 · 48 |
| ngram_hits | 1 · 2 | observed.ngram_hits | 1 · 2 |
| cache | cold · warm | cached_tokens | 0 · 3 · 82 · 86 · 90 |
| keep_alive_s | 300 | observed.keep_alive_remaining_s | 299.61–299.98 s |

The 0.6B Markdown throughput search selected two slots in all six validation rounds. With the separate first-text objective, the primed challenger won five out of six but the worst paired ratio was 0.394×. The tuner kept the reference. Preparing that cache would incur a separate request.

| Study | Successful | Measured RSS | Samples min | Median | Max | Shortest ms | Longest ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| tune-memory | 12 | 8 | N/A | N/A | N/A | 132.3 | 236.1 |
| tune-balanced | 14 | 10 | N/A | N/A | N/A | 132.7 | 262.0 |
| tune-memory-fast-rss | 18 | 18 | 2 | 3 | 4 | 138.0 | 237.4 |
| tune-balanced-fast-rss | 20 | 20 | 2 | 3 | 4 | 130.9 | 236.7 |
| tune-memory-final | 18 | 18 | 3 | 3 | 11 | 133.0 | 596.3 |
| tune-balanced-final | 20 | 20 | 2 | 3 | 4 | 130.0 | 238.1 |

Some early short requests finished between 220 ms host samples. Missing RSS invalidated the reference profiles for memory and balanced objectives. The fast-rss reruns used extra process readings at about 55 ms. The final implementation samples a handle bound to the current Windows runner at 55 ms intervals independently of host polling. A valid initial sample is mandatory when an explicit budget is configured. Earlier captures keep their original readings.

The first correction searches selected speculation on both Qwen3 0.6B and 8B. Each had only three independent validation pairs, too few for a finite two-sided distribution-free 95% median interval. A manually enabled Flash Attention candidate had the same observed setting as automatic mode, so it received no credit.

The 8B advisor learns from the first three observations per exact task. Among 54 later comparisons it chose ON 9 times. Always OFF used 79.91 s, always ON 69.08 s, and adaptive selection 76.99 s before switching costs. Only 18 held-out pairs had verified task checks. Adding the recorded incoming preload for each of 11 changes raised the adaptive **estimate** to 502.51 s. This estimate depends on those particular cold starts. No service was automatically switched.

Regression compares matching tasks and controls with at most one changed axis. Latency, TTFT, decode throughput, process working set, sensor-matched energy, draft acceptance, consistency and errors can each be reported. Missing or noncomparable data withhold alerts. The threshold is configurable, with 10% used in the regression exercise and percentage points for rate changes. These comparisons are screening rules without joint confidence guarantees.

On Qwen3 0.6B, a separate idle test compared 30 s and 90 s residency across a 35 s gap. 3/3 pairs verified expiration and output. A short timeout added median 1,459.5 ms to first text and 1,283.9 ms to overall latency. The effect includes loss of prefix reuse and reloading. Continuous warm searches keep this control fixed.

### Energy and sustained performance

Only GPU 0 board power was available on the Windows test system. The energy integral uses trapezoids and interpolated boundaries with at least two in-window samples and a maximum gap of 600 ms. It includes idle power and other applications. Short requests can be particularly sensitive to sensor cadence. No Windows CPU or whole-system wattage was available. Comparisons below require a matching sensor scope. Negative savings indicate increased estimated energy.

| Model | Workload | Energy pairs | J/token saved | Wall | Checks |
| --- | ---: | ---: | ---: | ---: | ---: |
| qwen3:8b | JSON edit | 6 | 66.10% | 2.498× | 12/12 pass |
| qwen3:8b | Markdown edit | 6 | 31.28% | 1.440× | 12/12 pass |
| qwen3:8b | Spelling correction | 6 | 32.69% | 1.395× | 12/12 pass |
| qwen3:8b | Exact copy | 6 | 19.12% | 1.179× | 0/12 pass · 12 capped |
| qwen3:8b | Change one number | 6 | 18.82% | 1.177× | 0/12 pass · 12 capped |
| qwen3:8b | Free generation | 6 | -1.36% | 1.035× | 0/12 constraints · 12 capped |
| gemma4:12b-it-qat | JSON edit | 6 | 51.33% | 1.914× | 12/12 pass |
| gemma4:12b-it-qat | Markdown edit | 6 | 20.16% | 1.189× | 12/12 pass |
| gemma4:12b-it-qat | Spelling correction | 6 | 20.50% | 1.196× | 12/12 pass |
| gemma4:12b-it-qat | Exact copy | 6 | 68.59% | 3.418× | 0/12 pass · 12 capped |
| gemma4:12b-it-qat | Change one number | 6 | 59.08% | 2.633× | 0/12 pass · 12 capped |
| gemma4:12b-it-qat | Free generation | 6 | -23.21% | 1.003× | 0/12 constraints · 12 capped |

The 8B single-slot sustained run finished 137/137 requests in a 300.38 s measurement window. The median decode throughput in the first and last 34 requests was 71.42 and 71.24 tok/s, a 0.25% decrease. Runner working set increased by 0.51 MiB between windows and page-file occupancy changed by −11.27 MiB. GPU temperature peaked at 72°C. This five-minute window does not establish long-term stability or rule out leaks. The first-text tail is much longer than its median.

| ms | P50 | P90 | P95 | P99 | Maximum |
| --- | ---: | ---: | ---: | ---: | ---: |
| End to end | 1,816.75 | 1,828.18 | 1,882.50 | 2,212.98 | 2,214.89 |
| First text | 20.39 | 22.89 | 59.64 | 423.60 | 449.19 |

![Five-minute 8B timeline, raw samples of speed, first text, working set and temperature](docs/benchmarks/figures/sustained-8b.svg)

### Monitoring cost and reliability

`tests/perf_hud_proxy.py` uses a disposable model host. A direct HTTP request and an annotated proxy request share that runner, collectors and a primed public prompt. The order alternates, and only identical output hashes and token/cache counts qualify. This isolates the extra route, excluding the common cost of the active collectors. Both versions recorded the final flight and validated a recording export without the synthetic prompt. The final column subtracts Ollama's reported backend-duration difference before taking the median.

| Warm 96-token fixture | Attributed / pairs | Added ms | Added % | Range ms | Δ TTFT ms | Residual ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 0.6B before | 12/12 | 24.45 | 8.160% | 11.67 to 38.06 | 7.97 | 25.84 |
| 0.6B after | 24/24 | 0.67 | 0.224% | -5.88 to 8.90 | 1.00 | 0.97 |
| 8B after | 16/16 | -0.46 | -0.041% | -10.39 to 16.77 | 0.69 | 0.84 |
| 0.6B private scope | 12/12 | 1.21 | 0.405% | -3.39 to 12.37 | 0.94 | 0.94 |

The two trace studies ran separately. All 48 corresponding requests had matching input count, prefix hits, output count and hash, accepted and proposed tokens, digest and layer placement. With tracing, 18 requests also had explicit per-step proposals and acceptance. Without tracing, all 18 retained counts but lacked the detailed steps. The percent change is the ratio of the separate medians minus one. The two studies were sequential, so load variation can affect the differences.

| Task | Drafting | Trace off ms | Trace on ms | Change | With steps, off | With steps, on |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| copy | OFF | 1,949.1 | 1,953.7 | +0.24% | 0 | 0 |
| copy | ON | 1,653.4 | 1,646.7 | -0.41% | 0 | 6 |
| edit | OFF | 1,959.7 | 1,947.2 | -0.64% | 0 | 0 |
| edit | ON | 1,644.9 | 1,639.7 | -0.31% | 0 | 6 |
| free | OFF | 1,830.6 | 1,828.3 | -0.13% | 0 | 0 |
| free | ON | 1,839.8 | 1,839.0 | -0.04% | 0 | 0 |
| markdown | OFF | 736.4 | 739.8 | +0.46% | 0 | 0 |
| markdown | ON | 518.0 | 519.2 | +0.21% | 0 | 6 |

Another test leaves the private engine, the 96-token limit, speculation and Lab safety meters unchanged. It alternates direct generation with and without the extra live HUD collectors, one subscriber to 4 Hz JSON snapshots, and in-memory recording. Both arms wait two seconds before the first request in a two-task block. The number beside each task indicates its order in that run. The test excludes the proxy, browser rendering and network delivery. Rows need a matching model, request, cache counts, load and output hash. Columns show separate medians and the median paired difference. Negative differences can reflect noise. All rounds in one file share a model load.

| Control | Order · task | Eligible | SM MHz | Direct ms | Observed ms | Added ms | Added % | Δ TTFT ms | Range ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| observer-8b-reversed | 1 · free | 12 / 12 | 420 | 1,573.06 | 1,586.12 | +1.95 | +0.124% | +5.10 | -63.23 … 160.39 |
| observer-8b-reversed | 2 · json | 12 / 12 | 1,995 | 299.38 | 299.23 | -1.03 | -0.344% | +0.19 | -2.13 … 2.26 |
| observer-8b | 1 · json | 12 / 12 | 420 | 523.92 | 517.72 | +4.64 | +0.781% | -13.21 | -204.13 … 139.46 |
| observer-8b | 2 · free | 12 / 12 | 1,995 | 1,384.83 | 1,385.55 | +0.69 | +0.050% | +0.25 | -8.27 … 14.34 |

The first task in each block varied more. For JSON, the range narrowed from −204 to +139 ms in first position to −2.13 to +2.26 ms in second position. SM MHz is the median across matched requests of the lowest recorded board clock during each request. The first position had 420 MHz and the second had 1,995 MHz. GPU wake-up is one possible explanation. We did not independently fix clock speeds, idle power or background activity.

The negative median on 8B is within measured variation. The Windows reader now checks file identity and byte anchors with a reusable handle. A 40-sample release microbenchmark on the sanitized log measured median 8.135 ms for an uncached capture and 0.271 ms for the app reader. A separate parser run handled 20,000 tasks (100,000 lines) in 0.173 s including fixture formatting. These are parser costs, distinct from token generation speed.

An initial 8B integration probe stopped when a previous load had not yet released VRAM. The scheduler now waits up to 30 s for the existing reserve. A Windows checkpoint lock interrupted the first 0.6B study. The checkpoint writer now closes the temporary handle and retries bounded sharing failures. A Windows native 8B mapping retained about 5,218 MiB of host working set and stopped on low available RAM. Where the bundled server advertises `--load-mode`, the Windows native path requests `none` and verifies it. The rerun completed 48/48 requests with all 37 layers on GPU, peak runner working set about 981 MiB and at least 5,374 MiB system memory available during sampling.

### Reproduce and audit

The [Windows archive](docs/benchmarks/windows-lab-v1.zip) contains **62 studies, 3,315 attempted requests, 3,295 successful requests and 1,363 verified timed pairs**, including parallel lanes and trials with incomplete output checks. 40 pair IDs were excluded. Of the timed pairs, 757 had proposals, 564 confirmed zero proposals and 42 had unknown or disputed counts. Attempts from stopped and interrupted studies remain identifiable. Supplementary controls and smoke tests are counted separately. The [archive guide](docs/benchmarks/README.md) describes each directory, hashes, plotting commands and individual reruns.

```sh
cargo build --locked --release
python tests/verify_evidence.py
python tests/run_lab_matrix.py --out plans ab-8b input-8b format-8b stress-8b
# Explicitly opt in to local inference.
python tests/run_lab_matrix.py --run --hud target/release/ollama-hud --out results ab-8b input-8b format-8b stress-8b
cargo test --locked --release --test drafts parser_burst -- --nocapture
cargo test --locked --release --test drafts measure_capture_io -- --ignored --nocapture --test-threads=1
```

Use `target/release/ollama-hud.exe` on Windows. Point `--models` at an installed model library when it differs from the active server. Model tags can change. Check model, weight and template digests in the archived JSON before comparing. No model is downloaded by the benchmark. See the [Ollama generation API](https://docs.ollama.com/api/generate), [llama.cpp speculative decoding](https://github.com/ggml-org/llama.cpp/blob/master/docs/speculative.md), [NVIDIA telemetry](https://docs.nvidia.com/deploy/nvidia-smi/index.html) and [our measurement handbook](docs/lab-methods.md).

## Historical Apple M2 · v0.4.0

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
