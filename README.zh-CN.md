# Ollama 座舱

[English](README.md) · **简体中文** · [网页回放演示](https://felixjiashengfu.github.io/ollama-hud/) · [Hugging Face 镜像](https://huggingface.co/spaces/felixfufu723/ollama-hud) · [GitHub 发布页](https://github.com/FelixJiashengFu/ollama-hud/releases)

<a href="https://github.com/FelixJiashengFu/ollama-hud#start-of-content" title="打开仓库后，点击右上角的 Star"><img src=".github/star-zh.svg" width="182" height="36" alt="在 GitHub 点星 · ollama-hud"></a>

[![CI](https://github.com/FelixJiashengFu/ollama-hud/actions/workflows/ci.yml/badge.svg)](https://github.com/FelixJiashengFu/ollama-hud/actions/workflows/ci.yml)
[![MIT 许可证](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

**在本机分析 [Ollama](https://ollama.com/) 推理，判断下一批任务是否值得开启投机解码。** 你可以跟踪一次请求、对照开关两组的耗时，再检查模型是否正确完成任务。桌面版、网页座舱、终端界面和命令行共用 Rust 引擎。

**[在浏览器体验批次规划](https://felixjiashengfu.github.io/ollama-hud/#planner)** · [下载 v0.6.0](#下载-v060) · [桌面版设置](desktop/README.md#桌面版) · [快速开始](#安装与快速开始)

[![观看 Ollama HUD 英文配音实机演示，比较开启和关闭草稿的实测结果](docs/views/batch-planner-video.webp)](https://felixjiashengfu.github.io/ollama-hud/watch/?lang=zh)

[观看 84 秒实机演示 · 英文旁白和中文字幕](https://felixjiashengfu.github.io/ollama-hud/watch/?lang=zh)

## 下一批任务值得切换吗？

在 Apple M2 上，我们让 Qwen3 1.7B 修正两处拼写错误，开关两组共 12 份回答全部正确。开启草稿后，每条请求节省的时间中位数为 **141 毫秒**，启动和预热新引擎需要 **1.66 秒**。假设关闭组已经预热，同一组实测数据会给出三种建议。

| 连续请求数 | 预计净节省 | 建议 | 原因 |
| ---: | ---: | --- | --- |
| 1 条 | −1.52 秒 | 保持关闭 | 启动和预热所需时间超过单条收益。 |
| 20 条 | +1.16 秒 | 需要复测 | 中位估计能回本，按最保守情况估算仍会亏时间。 |
| 100 条 | +12.44 秒 | 建议开启 | 即使按最小单条节省和最大准备耗时计算，整批仍可省时。 |

![Ollama HUD 0.6.0 在 Apple M2 上的实机画面。每种任务连续运行 100 条时，文字纠错建议开启，另外三项建议复测。](docs/views/planner-zh.png)

**这次提速最多的任务却没有通过校验。** Markdown 修改的配对加速比中位数达到 2.08×，但 12 份回答都未通过全文校验，因此规划器要求复测。

表中三种批量均由同一条纠错提示词的 **6 对实测请求**估算。两组各预热 2 次，上下文为 1,024 个 token，输出上限为 128 个 token。估算不含停机、排队等额外耗时。[M2 实测数据](docs/benchmarks/m2-planner.json) 来自 Ollama 0.40.21 附带的 llama-server 原生直连。[查看计算方法](docs/batch-planner.md)。

<details>
<summary><strong>展开查看回本计算和复测界面</strong></summary>

进入 **研究实验室 → 投机建议 → 批次规划**，填写同类请求数，也可设置首字和总耗时上限。点击 **详情与复测** 查看准备耗时和输出校验。按中位数估算，连续 12 条即可回本。用最小单条节省和最大准备耗时计算，则需要 35 条。本机模型匹配时，可将配置 **带入新建实验**，核对后再开始。

<img src="docs/views/planner-detail-zh.png" width="660" alt="启动及预热成本、12 条和 35 条两种回本估计、输出校验以及带入新建实验按钮">

</details>

[网页回放](https://felixjiashengfu.github.io/ollama-hud/#planner)可切换三个已保存的规划。本机命令行可直接用导出的实验计算其他批量，无需启动模型。

```sh
ollama-hud lab --plan docs/benchmarks/m2-planner.json --requests 100
ollama-hud lab --plan docs/benchmarks/m2-planner.json --retest correction --output retest.json
```

## 下载 v0.6.0

| 平台 | 桌面版 | 命令行版 |
| --- | --- | --- |
| Windows x64 | [桌面 ZIP](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-desktop-0.6.0-win32-x64.zip) | [ZIP](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-x86_64-pc-windows-msvc.zip) |
| macOS Apple Silicon | [桌面 ZIP](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-desktop-0.6.0-darwin-arm64.zip) | [tar.gz](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-aarch64-apple-darwin.tar.gz) |
| macOS Intel | [桌面 ZIP](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-desktop-0.6.0-darwin-x64.zip) | [tar.gz](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-x86_64-apple-darwin.tar.gz) |
| Linux x64 | [tar.gz](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-desktop-0.6.0-linux-x64.tar.gz) | [tar.gz](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-x86_64-unknown-linux-gnu.tar.gz) |

[下载全部软件包的 SHA-256 清单](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/SHA256SUMS.txt)。

发布包不含模型权重。桌面版可直接打开离线回放。若要实测，请使用本机 Ollama 和已安装的模型。

**[v0.6.0 发布说明](https://github.com/FelixJiashengFu/ollama-hud/releases/tag/v0.6.0)** · [浏览器查看真实配对](https://felixjiashengfu.github.io/ollama-hud/#research) · [研究实验室指南](docs/research-lab.md#研究实验室) · [指标与计算方法](docs/lab-methods.md#研究实验室指标手册) · [逐请求草稿归属](docs/draft-telemetry.md#如何核对草稿统计) · [实测与复现](PERF.md)

## 什么时候开启 N-gram 投机解码？

本次在 RTX 2080 上测试了 Qwen3 8B Q4_K_M。**修改 JSON 的加速比中位数为 2.50×**，两组共 12 份输出全部通过字段校验。自由生成任务的六轮测试都没有提出草稿。另一个指定修改 5% 行的任务接受了所有草稿，但输出达到上限，未通过全文校验。研究实验室分别展示速度、草稿统计和任务质量。

![Windows 实机研究实验室。每个散点来自同一任务的关闭和开启配对。右侧比较不同任务，并保留无候选的计时结果。](docs/views/research-zh.png)

按 **Alt+L** 或点击「研究实验室」。选择散点可核对两次请求的编号、首段输出、解码、前缀复用、质量检查和草稿记录。在线演示只读。本机运行请使用上方下载包。

| 任务 | 采纳 / 提出 | 加权采纳率 | 关闭耗时中位数 | 开启耗时中位数 | 配对加速比 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 修改 JSON | 198 / 288 | 68.75% | 746 ms | 300 ms | 2.50× |
| 修改 Markdown | 126 / 576 | 21.88% | 745 ms | 522 ms | 1.44× |
| 拼写纠错 | 120 / 576 | 20.83% | 742 ms | 531 ms | 1.40× |
| 复制原文，截取前缀 | 264 / 1,920 | 13.75% | 1,968 ms | 1,665 ms | 1.18× |
| 自由生成 | 0 / 0 | N/A | 1,919 ms | 1,842 ms | 1.03× |

环境为 Windows 11、Ollama 0.40.21 和 CUDA。上下文 2,048，输出上限 128，每组预热两次。每项任务做六轮交替配对。加速比先逐轮计算再取中位数，可能与两列耗时中位数的比值不同。无候选时的计时差异不能归因于采纳草稿。复制任务的单轮加速比从 0.49× 到 1.43×，波动较大。[完整 JSON](docs/benchmarks/rtx2080-ab.json) · [逐请求 CSV](docs/benchmarks/rtx2080-ab.csv) · [全部 18 种负载](docs/benchmarks/figures/paired-workloads.svg)

```sh
cargo build --locked --release
# 先启动本机 Ollama，再启动网页座舱
cargo run --locked --release -- serve --open
# 在另一终端检查后端与已安装模型
cargo run --locked --release -- lab --catalog
# 需要相同的本机模型标签。此命令会启动 216 次计时请求和额外预热
cargo run --locked --release -- lab --config docs/benchmarks/rtx2080-ab.json --output results.json --csv results.csv
python tests/audit_lab.py results.json --min-per-group 5 --with-csv
```

实验只使用私有本机进程，不修改常用服务的设置。在「实验历史」里可以排队、暂停、恢复、取消和导出。默认只保存输出摘要与检查结果。自动调优先筛选，再独立复测。模型对比、上下文与 KV、稳定性、能效、诊断和回归页面都以实测值为依据，缺少数据时显示 N/A。

![真实配对请求的时间线，分开标注客户端计时、运行器时长与任务核验。没有时间戳的阶段不会补画。](docs/views/timeline-zh.png)

## 采纳率更高，为什么反而提速更少？

同一份 20 行记录，让 Qwen3 8B 分别改写 0% 到 100% 的行。八档各测六轮，**96 份回答逐字校验全部正确**。修改 20% 时每次采纳 **98/144** 个草稿，采纳率为 68.06%，中位加速比 **2.61×**。修改 60% 时采纳率达到 91.67%，但只有 **44/48** 个草稿，实际加速 **1.39×**。全部修改时没有提案，计时比为 0.997×。

![受控修改八种比例。依次展示每次请求的采纳和拒绝数量、加权采纳率、全部 48 组计时比。](docs/benchmarks/figures/controlled-edits.svg)

[交互查看八档修改比例](https://felixjiashengfu.github.io/ollama-hud/#edits) · [实测 JSON](docs/benchmarks/rtx2080-edits.json) · [CSV](docs/benchmarks/rtx2080-edits.csv)

[查看采纳率实测为 0% 的减速案例](https://felixjiashengfu.github.io/ollama-hud/#rejected)。另一项原生直连实验中，匹配长度为 6，草稿上限为 16。累计提出 18,252 个候选，采纳 0 个，**48 对全部变慢**。每对回答的摘要相同，96 份都未通过严格格式校验。该组使用不同模板和提示词，请在同一配置内比较开关效果。

## 相同的采纳率，时间花在了哪里？

让 Qwen3 8B 在同一段 JSON 前先阅读不同长度的合成记录，固定上下文上限为 8,192。**48 份回答逐字一致，全部通过字段校验**。每次开启投机解码都采纳 33/48 个候选，采纳率始终为 68.75%。实际输入从 105 增至 6,538 个 token 时，端到端中位加速比从 **2.38× 降到 1.14×**。纯解码吞吐比仍在 2.73–2.80× 之间。开启组的预填时间占比中位数从约 20% 增至 92%。

[打开交互式输入长度实验](https://felixjiashengfu.github.io/ollama-hud/#prefill) · [原始 JSON](docs/benchmarks/rtx2080-input.json) · [CSV](docs/benchmarks/rtx2080-input.csv) · [完整实验数据包](docs/benchmarks/windows-lab-v1.zip)

![固定 JSON 编辑目标、四种实际输入长度。纯解码提速接近，整段请求的相对收益随预填成本增加而缩小。](docs/benchmarks/figures/input-cost.svg)

用「输入长度实验 · 8K」复测，或选「仅任务校验全通过的组」检查哪些任务已正确完成。模型库放在其他磁盘时，可用 `ollama-hud lab --models "模型库路径" --catalog` 临时读取，无需更改现有服务的配置。

[实测结果](PERF.md)还包括部分 GPU 卸载的 12B、双槽推理、最高 512 的输出上限、0.6B 的 32,768 上下文和 8B 的五分钟持续测试。[数据说明](docs/benchmarks/README.md)介绍如何在没有 GPU 的电脑上独立复核实验包。

## 先看输出是否正确，再看加速比

在同一份 12 行记录上，Qwen3 8B 会在换行前多加两个空格。原提示词的两项任务共 24 份回答，逐字核对全部失败。明确要求纯文本、LF 换行和行尾不加空格后，**24 份回答全部正确**。复制和单数字修改的配对中位加速比分别为 **5.81× 和 4.87×**。四个提示词的输出上限都是 512。提示词和输出 token 都有变化，不能把提速单独归因于空格。

[查看全部 24 对](https://felixjiashengfu.github.io/ollama-hud/#format) · [JSON](docs/benchmarks/rtx2080-format.json) · [CSV](docs/benchmarks/rtx2080-format.csv) · [对照图](docs/benchmarks/figures/format-control.svg)

本地复测时，在投机解码性能基准测试里选「格式对照 · 输出 512 token」。再切换「仅任务校验全通过的组」，检查哪些任务既正确又快速。

[回放四次真实请求](https://felixjiashengfu.github.io/ollama-hud/?recording=drafts)可查看 Qwen2.5 0.5B 的逐条记录。前三次分别报告 35/35、101/181 和零候选。第四次被取消，草稿计数留空。[下载录制文件](demo/draft-flights.json)。

## 早期 Apple M2 实机推理

以下数据来自 v0.4.0 的历史实验。设备和模型均不同，未与本次 CUDA 结果合并。

4 条独立请求共生成 **384 个 token**。从串行切换到 4 路并发后，整批耗时从 3.13 秒降到 1.11 秒，吞吐从 **122.5 提高到 347.3 tok/s**。单条请求发出后，首 token 等待时间的中位数从 10.7 毫秒升至 23.7 毫秒。即使固定种子，也只有 **5／20** 对答案逐字相同，因此默认仍为串行。

![新版基准实验室实机截图，展示三档并发校准、整批吞吐、首 token 延迟和前后两批答案对比](docs/views/parallel-zh.png)

*截图来自 v0.4.0 的一次实时运行。下表取自另外一组受控实验，报告多轮中位数。[在线演示](https://felixjiashengfu.github.io/ollama-hud/) 使用录制数据。*

### 哪些任务能提速？

测试环境为 Apple M2、16 GiB 统一内存、Metal、Ollama 0.40.25、`qwen2.5:0.5b` Q4_K_M，上下文为 2,048 个 token。每行均在同一台机器上配对测试 5 轮，合并重复任务一项为 3 轮。

| 任务 | 对照设置 → 优化设置 | 耗时中位数 | 耗时变化 |
| --- | --- | ---: | ---: |
| 4 条独立请求，每条 96 个 token | 串行 → 4 路并发 | 3,135 → 1,106 毫秒 | **减少 64.7%** |
| 共用背景材料的 9 个问题 | 输入顺序 → 前缀分组 | 3,205 → 1,675 毫秒 | **减少 47.7%** |
| 去掉共同背景后的同一组问题 | 输入顺序 → 前缀分组 | 1,095 → 1,052 毫秒 | 减少 3.9%，波动范围重叠 |
| 4 条请求，其中 2 条完全重复 | 全部生成 → 复用 2 条 | 3,182 → 1,611 毫秒 | 减少 49.4% |
| 复述记录，前 128 个 token | 关闭 → 开启 N-gram 投机解码 | 1,148 → 244 毫秒 | **减少 78.7%** |
| 修改一个数值，前 128 个 token | 关闭 → 开启 N-gram 投机解码 | 1,106 → 348 毫秒 | **减少 68.5%** |
| 自由生成解释，前 128 个 token | 关闭 → 开启 N-gram 投机解码 | 1,131 → 1,240 毫秒 | **增加 9.7%** |

共享背景的测试中，前缀分组前后 45 对答案全部相同。后三项单请求测试把温度设为 0，15 对输出全部相同。逐字相同只能说明结果一致，答案质量仍需另行评估。模型预热本身耗时约 542 毫秒，提前完成后，发送问题到首 token 的等待时间从 593 毫秒降至 65 毫秒。

[测试方法与限制](PERF.md) · [前缀分组与预热原始数据](docs/benchmarks/m2-prefix.json) · [并发、去重与投机解码原始数据](docs/benchmarks/m2-parallel.json)

## 一段录制能告诉你什么

![英文驾驶舱回放 Gemma 4 的解码阶段，主仪表显示吞吐、上下文和显存用量](docs/views/cockpit.webp)

内置回放录自 NVIDIA RTX 2080（8 GiB 显存）与 AMD Ryzen 9 9950X3D 运行 `gemma4:12b-it-qat` 的会话。文件内的 **56 帧快照覆盖 56.852 秒**，另有 600 个历史采样点和两条试飞记录。其中一次请求在开始生成前加载了 51 秒以上。回放摘要的循环时长为 57.9 秒（含末帧停留的一秒），解码瞬时峰值为 20.57 tok/s。表格给出两次请求各自的平均速度。

| 录制中的请求 | 模型加载 | 首词元延迟 | 预填充 | 解码 | 输出词元数 | 录制中的 CPU 与 GPU 能耗 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 加载较快 | 0.006 秒 | 0.445 秒 | 90.09 tok/s | 16.32 tok/s | 328 | 5,017 J |
| 加载较慢 | 51.78 秒 | 52.36 秒 | 75.41 tok/s | 14.01 tok/s | 324 | 10,862 J |

两条记录的 `cold` 均为 `false`，表格描述的是实际观测到的加载时差。要归因或比较机器，请控制变量并重复测量。数据取自文件中的两条 `flights` 记录。[内置录制](demo/demo.json)

```sh
ollama-hud replay-info demo/demo.json
ollama-hud serve --open --replay demo/demo.json
ollama-hud tui --replay demo/demo.json
```

公开演示直接在浏览器中回放内置文件。本地运行 `serve --replay` 时，浏览器、终端客户端和 HTTP 接口都能读取同一段回放。要测量自己的机器，请启动实时模式。

## 安装与快速开始

### 回放样本或监控本机

从源码编译需要 Rust 1.88 或更新版本。回放可以独立运行。要进行实时监控，请启动本机 Ollama 并准备任意一个已安装模型。以下命令以 `qwen3:4b` 为例。[安装 Rust](https://rustup.rs/)

```sh
git clone https://github.com/FelixJiashengFu/ollama-hud.git
cd ollama-hud

# 回放录制会话
cargo run --locked --release -- serve --open --replay demo/demo.json

# 或另行启动实时监控
cargo run --locked --release -- serve --open
```

请使用终端打印的本机访问地址，通常是 <http://127.0.0.1:8765/>。无桌面的机器可省略 `--open`。在另一终端运行下列命令，或通过网页生成面板发起推理。

```sh
ollama pull qwen3:4b
ollama run qwen3:4b
```

执行 `cargo install --path . --locked` 可把程序安装到 Cargo 的可执行文件目录。源码仓库还提供 macOS 和 Linux 的 `./start-cockpit.sh`，以及 Windows 的 `Start-Cockpit.cmd`。启动脚本默认打开仅限本机访问的网页。需要手机访问时，请显式传入 `--open --lan`。从源码仓库启动时，Windows 脚本可回退到旧版 Deno 与 PowerShell 服务，为网页提供实时遥测、生成和历史曲线。终端界面、录制、Prometheus 和跨设备持久化试飞记录由 Rust 引擎提供。

### 发布包构建目标

从上方下载对应平台的命令行版。解压后，在 macOS 或 Linux 上运行 `./ollama-hud --open`，在 Windows PowerShell 中运行 `.\ollama-hud.exe --open`。实时推理需要本机已安装 Ollama 和模型。

| 平台 | 构建目标 | 压缩包名称 |
| --- | --- | --- |
| Windows x64 | `x86_64-pc-windows-msvc` | `ollama-hud-x86_64-pc-windows-msvc.zip` |
| macOS Apple Silicon | `aarch64-apple-darwin` | `ollama-hud-aarch64-apple-darwin.tar.gz` |
| macOS Intel | `x86_64-apple-darwin` | `ollama-hud-x86_64-apple-darwin.tar.gz` |
| Linux x64 | `x86_64-unknown-linux-gnu` | `ollama-hud-x86_64-unknown-linux-gnu.tar.gz` |

[GitHub 发布页](https://github.com/FelixJiashengFu/ollama-hud/releases) · [构建与打包工作流](.github/workflows/release.yml)

## 网页面板和语言切换

使用 **布局** 选择器切换视图，使用语言按钮在简体中文和英文之间切换。偏好保存在当前浏览器中。切换视图会改变面板布局和信息密度，当前会话与数据源会继续运行。

| 视图 | 适用场景 |
| --- | --- |
| **驾驶舱** | 通过战斗机平视显示器风格的主仪表，查看即时解码速度、GPU 负载和上下文用量。 |
| **运行总览** | 浅色控制台中优先显示实时指标和近期试飞记录。 |
| **基准实验室** | 把生成控制和最新遥测曲线放在一起，便于对比提示词、上下文和思考模式。 |
| **紧凑模式** | 收起占用空间的表盘，在较小空间里容纳更多读数和表格。 |

点击网页工具栏上的 **使用指南**，查看连接 Ollama、理解延迟和吞吐量、重复基准测试、诊断上下文与 KV 缓存压力、理解思考与工具调用、导出录制以及设置手机访问和 Prometheus 的步骤。界面术语会随语言切换。模型标签、API 字段名、计量单位和原始诊断文本保留来源中的写法。

### 定位峰值与对比测试

* **逐段回放**。Windows 可双击 `Start-Replay.cmd`，其他平台运行 `ollama-hud serve --open --replay demo/demo.json`。时间轴显示采样解码速度。点击 **峰值** 会暂停在采样速度最高的一帧，进程内部的瞬时峰值可能更高。拖动时间轴可定位并暂停。选中滑块后，方向键每次移动 1 秒，按住 Shift 则移动 5 秒。菜单支持 0.25× 至 4× 倍速。
* **查看同一时刻的读数**。在遥测趋势图上悬停、轻点或按方向键，查看当时的 CPU、GPU、内存、功耗和温度。按 Esc 隐藏游标。主仪表按当前帧显示，飞行记录和对比下拉框保留整段录制的数据。
* **对比试飞**。保存两次试飞后，在试飞面板中选择 A 和 B。当 A 大于零时，变化率为 `100 × (B − A) / A`。CPU 或 GPU 能耗通道缺失或不一致时，界面不计算能耗差值。分析前请核对工作负载、参数和硬件。

静态演示的播放进度只影响当前网页。Rust 回放服务的所有已授权观看者共享进度、暂停状态和倍速。终端的暂停键仍然只冻结当前屏幕。

### 面板截图

| 驾驶舱 · 英文 | 运行总览 · 简体中文 |
| --- | --- |
| ![驾驶舱 · 英文](docs/views/cockpit.webp) | ![运行总览 · 简体中文](docs/views/operations.webp) |

| 基准实验室 · 英文 | 紧凑模式 · 简体中文 |
| --- | --- |
| ![基准实验室 · 英文](docs/views/bench.webp) | ![紧凑模式 · 简体中文](docs/views/compact.webp) |

四张截图均取自内置录制中采样解码速度最高的一帧。[打开网页回放演示](https://felixjiashengfu.github.io/ollama-hud/)

## 实用操作

### 并行推理与投机解码

下面两条启动命令任选其一。第一条为本机模型开启 4 个并行槽位，第二条额外请求 N-gram 投机解码，适合保留大段原文的局部改写。

```sh
ollama-hud launch --parallel 4 --open
ollama-hud launch --parallel 4 --speculative --open
```

`launch` 会在本机空闲端口启动独立的 Ollama。可用 `--ollama-bin 路径` 和 `--models 目录` 指定程序和已有模型库。仅子进程设置 `OLLAMA_NO_CLOUD=1` 和 `OLLAMA_NOPRUNE=1`，使用临时主目录、日志和服务端试飞记录。按 Ctrl+C 退出前请导出需要保留的结果。已有 Ollama 及其设置保持不变，同时运行多个实例会增加内存占用。连接现有服务请用 `serve`。

- **多条长回答**。在「基准实验室」展开「批量推理」，选「长回答示例」，填写种子，先以 1 路运行。点击「校准并发数」和「应用推荐值」，再运行同一批。页面会比较耗时和逐字相同的答案数，仅在当前页内存中保留上批成功的提示词和答案用于对照。即使固定种子，并发时答案也可能不同。
- **校准**。预热一次后发送 24 条合成短请求，对 1、2、4 路各测两轮，取较低的吞吐和较高的首 token 延迟中位数。达到最快档吞吐 90% 的档位中，推荐并发数最小的一档。提高服务端并行槽位数需要更多上下文内存，首 token 延迟也可能变长。请用自己的任务复测。[Ollama 并发说明](https://docs.ollama.com/faq#how-does-ollama-handle-concurrent-requests)
- **同批去重**。填写非负整数种子后，可勾选共用答案或使用 `--merge-duplicates`。同一批内逐字节相同的输入只生成一次。复用行的 `reused_from` 指向原始序号（从 0 开始），生成计数为空，整批吞吐只统计实际生成的 token。希望同一问题得到多个独立回答时请保持关闭。
- **局部改写**。在「试飞基准测试」选择「局部改写」。层与缓存面板保留最近一次运行器报告。查看本次请求时，请打开飞行记录中对应行的草稿列。日志缺失或并发重叠时可能无法归属。实测 0/0 表示没有候选，0/96 表示提出 96 个且全部被拒绝。测量实际加速比请使用[研究实验室](docs/research-lab.md#研究实验室)。

<p align="center"><img src="docs/views/drafts-zh.png" width="490" alt="M2 实机运行时的 N-gram 候选采纳数、模型层和 Metal 缓存分配"></p>

*这次复述任务中，运行器采纳了全部 113 个候选 token。图中的 100% 仅表示这一次的候选采纳率，不能用来衡量答案准确率。*

在另一终端把 `OLLAMA_HOST` 设为启动时打印的 **Ollama 地址**，或用 `--ollama` 指定。客户端默认逐条发送，`--parallel` 支持 1 至 8 路，与服务端槽位数分开设置。

```sh
ollama-hud tune --model qwen2.5:0.5b --ctx 2048 --think off > calibration.json
ollama-hud batch --model qwen2.5:0.5b --input prompts.json --ctx 2048 --parallel 4 --seed 42 > parallel.json
```

### 预热与批量推理

在 **基准实验室 → 试飞基准测试** 中选好模型和上下文，取消勾选「冷启动」，点击 **预热 · 10 分钟**。座舱用空请求提前加载模型，你可以同时准备问题。预热需要时间和内存，后续请求或内存压力可能改变驻留时间。[Ollama 模型驻留说明](https://docs.ollama.com/faq#how-do-i-keep-a-model-loaded-in-memory-or-make-it-unload-immediately)

**对同一组资料反复提问** 时，展开 **批量推理**，点击「共享长文示例」或用单独一行 `---` 分隔 1 至 64 条完整、相互独立的提示词。把原文放在问题前面，确保每条都能放入所选上下文。默认每条请求都交给 Ollama 重新生成。座舱按输入顺序显示答案，可导出 JSON。导出的文件可能含模型的思考文本。

Rust 引擎比较原序和分组后相邻提示词的公共前缀总字节数。若分组至少能多复用 128 字节的相邻前缀，就按前缀顺序调度，默认逐条执行。实际命中由 Ollama 决定。适合长输入、短回答，已缓存所有文档时收益可能很小。只作用于这里提交的批次，不会改动其他客户端的请求、模型参数文件或 `bench` 的执行顺序。

命令行接受 UTF-8 JSON 字符串数组。下面第一条命令只生成示例输入，不会调用或卸载模型。

```sh
python3 tests/perf_batch.py --print-input > prompts.json
ollama-hud batch --model qwen2.5:0.5b --input prompts.json --ctx 2048 --max-tokens 16 --seed 42 > answers.json
```

默认 `--order prefix`，加 `--order input` 可按输入顺序运行。在相同的模型和初始缓存状态下比较整批耗时，固定种子也不能保证所有运行器逐字复现结果。[实测数据和复测脚本](PERF.md#batch-inference) 包含共享背景和无共享背景两组。若中途某条请求失败，CLI 返回非零退出码，JSON 中保留已完成的条目并设置 `summary.done=false`。

### 分开测量预填充与解码

1. 在网页生成面板中选择一个模型，或使用 `bench`。对比时固定提示词、模型标签、上下文、思考模式和输出词元上限。
2. 用 **短答** 观察响应速度，用 **中等输出** 观察较长的解码过程，用 **长输入** 观察预填充，用 **代码** 测试代码生成。
3. 分别比较预填充速度、解码速度和首词元延迟。首词元延迟包含客户端等待时间，模型加载、排队和预填充都可能影响它。
4. 重复执行同一任务，把热运行和先卸载再运行的数据分组。对比能耗时避免并发请求，并记下哪些功率通道能提供数据。

```sh
ollama run qwen3:4b "Reply with OK."
ollama-hud bench --model qwen3:4b --presets sprint --repeat 3 --think off --json warm.json --csv warm.csv
ollama-hud bench --model qwen3:4b --presets sprint --repeat 3 --think off --cold --json cold.json --csv cold.csv
ollama-hud bench --model qwen3:4b --prompt "Give two practical uses of a ring buffer." --max-tokens 128 --ctx 4096
```

命令行会向 `/api/generate` 发出流式请求。TTFT 从发出请求开始计时，到收到首个非空的回答或思考片段为止。Ollama 在流的最后一个对象中提供生成相关的计数和计时。结果表列出单次运行的数据，汇总会合并成功的运行并给出解码均值、P50 和 P95。要计算某一工作负载的分位数，每份报告请选择一个预设。基准测试报告与面板中的试飞日志独立保存。`--cold` 会在每轮前请求卸载模型，并通过 `/api/ps` 确认模型已退出驻留列表。操作系统仍可能缓存模型文件。[Ollama 生成 API](https://docs.ollama.com/api/generate)

### 排查变慢的原因

| 现象 | 建议对照 |
| --- | --- |
| 等首个片段很久，后续生成速度正常 | 查看模型加载时间和预填充速度。长提示词和模型思考都会改变初始等待时间。 |
| 相同模型和提示词下，解码速度变慢 | 比较 CPU/GPU 层分配、内存压力、可观测频率和温度。固定上下文和生成设置后，每次只改一个变量。 |
| 上下文告警，或占用与预期不符 | 对比运行器上下文上限、模型声明的上限和请求设置。长对话、模板和思考内容都会占用可见文字之外的词元。 |
| Ollama 可连接，但页面没有推理主机的 GPU 数据 | 如果 API 在远端，请在 Ollama 所在主机运行座舱，或连接那台主机上的座舱服务。 |
| 功耗、层分配或缓存字段为空 | 检查驱动计数器或日志是否提供对应字段。空值表示当前采集器没有该项读数。 |

### 观测思考与工具调用

在 **试飞基准测试** 中，用同一个模型和提示词对比模型支持的思考设置。首词元延迟有时对应首段思考内容，它可能早于首段回答正文。模型要求使用命名思考档位时，可选择保持模型默认设置。要观察工具调用，请由外部客户端向 Ollama Chat API 发送带工具参数的请求，再查看座舱可读取的运行时遥测。内置试飞面板通过 Generate API 处理文本提示词。[思考设置](https://docs.ollama.com/capabilities/thinking) · [工具调用](https://docs.ollama.com/capabilities/tool-calling)

### 筛选与导出飞行记录

在 **飞行记录** 中按模型搜索或按请求来源筛选，比较内置试飞与其他客户端发出的请求。标为 **估算** 的记录使用运行器采样数据。点击 **导出** 可下载当前筛选结果的 CSV。两种界面语言使用相同的 CSV 列名，缺失的读数保留为空单元格。

### 录制、回放和分享

在网页工具栏上点击 **录制** 开始采样，点击 **停止并导出** 下载 JSON。命令行模式可以在启动时开启录制，并通过 Ctrl+C 正常退出和导出文件。在 Unix 系统上，服务收到 SIGTERM 时也会写出录制。

```sh
ollama-hud serve --record session.recording.json
ollama-hud replay-info session.recording.json
ollama-hud serve --open --replay session.recording.json --replay-speed 1.5
```

录制采集满 7,200 帧快照后自动停止，按默认 250 ms 推送间隔约为 30 分钟。快照仍在当前会话内时，也可以通过 `GET /api/record/export` 下载录制。回放文件还可能包含历史点、试飞摘要和运行时元数据。导出会遮盖常见文件路径中的用户名段。公开分享前，请检查文件中是否含有内部主机名、模型名和其他可识别信息。试飞日志按运行保存摘要，回放文件保留带时间戳的遥测快照。

### 用手机查看

1. 在 Ollama 主机上运行 `ollama-hud serve --open --lan`，并将两台设备连接到同一受信任网络。
2. 在主机网页上打开 **手机访问** 并扫描本地生成的二维码。若主机有多张网卡，请选与手机同网段的地址。
3. 如果主机防火墙提示访问授权，只允许目标专用网络。

局域网模式监听所有 IPv4 网卡。首次扫码会用访问码换取带 HttpOnly 属性的 Cookie。持有访问码的客户端可以使用面板上的远程操作。内置服务使用 HTTP，请保管好访问码，并仅在受信任网络内使用。需要更换访问码时，停止进程、删除对应的 `.cockpit-key` 后重启。工作目录中的旧访问码文件优先于配置数据目录中的文件。

## 终端界面

```sh
ollama-hud tui
ollama-hud tui --view drafts --lang zh
ollama-hud tui --replay demo/demo.json --lang zh --view focus
ollama-hud tui --url http://192.168.1.10:8765 --key ACCESS_KEY
```

终端界面支持本地独立采集、文件回放，以及连接现有座舱服务。本地独立采集时传入 `--record PATH` 可以在启动时开启录制。请在你想观察的主机或网络上启动服务。也可通过环境变量 `COCKPIT_KEY` 为局域网连接提供访问码。

| 按键 | 操作 |
| --- | --- |
| `Tab` | 在综合座舱、推理专注、飞行日志和草稿统计之间切换。 |
| `l` | 在简体中文和英文之间切换。 |
| `p` 或 `Space` | 暂停或继续刷新界面，后台采集、回放与录制继续运行。 |
| `↑` / `↓` 或 `k` / `j` | 滚动试飞记录。 |
| `r` | 停止并保存通过 `--record <PATH>` 启动的独立录制，或对同一路径开始下一段录制。 |
| `q`、`Esc` 或 Ctrl+C | 退出并保存尚未写出的独立录制。 |

## 架构与数据来源

```mermaid
flowchart LR
    O["Ollama API<br/>链路与已载入模型"] --> S["Rust 会话状态"]
    L["本机运行器 /slots 与 /props<br/>server.log"] --> S
    H["GPU、操作系统与进程采集"] --> S
    S --> F["试飞记录与滚动历史"]
    S --> R["回放录制"]
    R --> S
    S --> W["网页与远程终端<br/>SSE 快照"]
    S --> T["独立终端界面"]
    S --> P["JSON API 与 Prometheus"]
    O --> I["本地模型与后端能力"]
    I --> Q["研究实验室队列"]
    Q --> B["串行隔离引擎"]
    B --> M["槽位证据、计时与资源采样"]
    M --> J["本机实验记录"]
    J --> A["配对、校验与统计分析"]
    A --> U["网页与桌面实验室"]
```

| 来源 | 采集内容 | 可用条件 |
| --- | --- | --- |
| Ollama `/api/ps`、`/api/version`、`/api/show`、`/api/tags` | 已加载模型、驻留状态、模型架构和元数据 | `/api/ps` 约每秒轮询一次。元数据在建连或需要时获取，并进行缓存。 |
| 本机运行器 `/slots`、`/props` 和 `server.log` | 请求阶段、上下文、即时解码、模型分配和运行耗时 | 取决于运行器发现、接口字段、日志格式和权限。槽位轮询目标约为 200 ms，日志更新约为 500 ms。面板跟踪每个运行器的一个活跃槽位，因此并发请求的指标会按所跟踪的槽位呈现。 |
| NVIDIA `nvidia-smi` | GPU 利用率、显存、温度、功耗、频率和其他受支持字段 | 受监控主机需要兼容的驱动和命令行工具。采集器会尝试当前驱动支持的查询字段。 |
| Apple Silicon `ioreg`、Linux AMD DRM `sysfs` | Apple GPU 活动和统一内存分配，或 AMD 利用率、显存与已开放的传感器读数 | Apple GPU 使用共享系统内存，读数取决于 IOAccelerator 提供的字段。AMD 的读数依赖内核通过 sysfs 开放的可读驱动文件。 |
| `sysinfo` 与平台专用系统计数器 | CPU、内存、交换空间、Ollama 进程占用、分页，以及可用的 CPU 封装功耗 | Windows PDH 能量计数器和 Linux powercap RAPL 的可用性取决于硬件、系统和权限。 |

若要看到推理主机的 GPU、进程、日志和运行器遥测，请在推理主机上运行座舱。Ollama 使用本机环回地址时，引擎会读取本机日志和运行器内部接口。连接远端 Ollama 时，模型元数据来自远端 HTTP API，主机硬件读数来自运行座舱的机器。

### 能耗口径与单位

对相邻两次有效的 GPU 板卡功率采样，以 `(P₀ + P₁) / 2 × Δt` 计算新增能量，其中功率用瓦表示，采样间隔用秒表示。采集器跳过缺失采样以及超过十秒的采样间隔。CPU 能耗来自平台提供的封装级能量计数器变化量。有可用功率读数时，引擎最多外推两秒。单次请求的估算采用观测窗口两端的累计读数之差。进程共享这些硬件，因此同时推理或后台任务也可能贡献到同一段观测。合计 W 和 J 仅覆盖可用的 CPU 封装与 GPU 板卡通道，不含其他部件或电源转换损耗。比较 `tok/J` 时，请选用能耗通道覆盖一致的运行。`MiB` 与 `GiB` 使用二进制单位。

## HTTP API 与 Prometheus

参见[研究实验室接口](docs/research-lab.md#command-line-and-api)和[草稿归属规则](docs/draft-telemetry.md#如何核对草稿统计)。实验室和扩展任务历史仅供本机环回访问，即使开启局域网功能也一样。保留运行器最近一次报告的旧字段。查询单次请求时，请使用它自己的 `drafts` 对象。

访问启动时打印的地址。下列接口由 Rust 引擎提供，局域网客户端需要先完成认证。

| 方法 | 路径 | 数据或操作 |
| --- | --- | --- |
| GET | `/api/health` | 引擎版本、平台、运行时间、录制状态和 Ollama 连通性。 |
| POST | `/api/batch/tune` | Rust 实时模式。发送 `model`，可选 `ctx` 和 `think`。六行 NDJSON 测量值之后是包含 `profiles` 与 `recommended` 的汇总。校准与批量推理互斥。 |
| POST | `/api/batch` | Rust 实时模式。提交 `{"model":"qwen2.5:0.5b","prompts":["问题一","问题二"],"max_tokens":128}`，可选 `order`、`ctx`、`seed`、`think`、`parallel`、`merge_duplicates`。每完成一条返回一行 NDJSON，`index` 从 0 开始，末行有 `done:true` 或 `error`。请求体上限 8 MiB，每批生成文本合计上限 16 MiB。并发批次返回 429，断开连接会取消后续请求。 |
| GET | `/api/snapshot` | 当前遥测的 JSON 快照。 |
| GET | `/api/stream` | 先发送初始快照，随后推送服务端事件（SSE）。实时模式默认间隔为 250 ms。回放模式会跳过重复帧，并推送控制状态变化。 |
| GET | `/api/replay` | 返回由 `[相对毫秒数, 解码速度]` 组成的曲线。当前时钟可从快照的 `engine.playback` 读取。 |
| POST | `/api/replay` | JSON 可指定 `paused`、`positionMs`（从 0 到总时长之前）或 `speed`（0.125–16）。实时模式下两个回放接口均返回 409。 |
| GET | `/api/history` | 最多 600 个历史点，实时模式下约每秒一个。 |
| GET | `/api/flights`、`/api/stats` | 试飞记录及按模型汇总的数据。 |
| POST、DELETE | `/api/flights` | 写入记录或清空记录库。 |
| GET | `/api/lan` | 局域网配对信息，本机环回访问可获取配对地址和二维码。 |
| POST | `/api/record/start`、`/api/record/stop` | 启动或停止录制。 |
| GET | `/api/record/status`、`/api/record/export` | 查询录制进度或导出 JSON。已有导出任务时，并发导出请求返回 429。 |
| GET | `/metrics` | Prometheus 文本格式指标。 |
| GET、POST | `/ollama/api/tags`、`/ollama/api/ps`、`/ollama/api/generate` | 实时模式下向 Ollama 转发模型列表和生成请求。模型列表与驻留查询使用 GET，生成使用 POST。 |

```sh
curl -fsS http://127.0.0.1:8765/api/health
curl -fsS http://127.0.0.1:8765/api/snapshot
curl -fsSN http://127.0.0.1:8765/api/stream
```

以下配置适用于和座舱服务部署在同一台机器上的 Prometheus。

```yaml
scrape_configs:
  - job_name: ollama-hud
    scrape_interval: 2s
    static_configs:
      - targets: ["127.0.0.1:8765"]
```

可先观察 `ollama_hud_decode_tokens_per_second`、`ollama_hud_models_loaded`、`ollama_hud_gpu_memory_used_mib` 和 `ollama_hud_gpu_power_watts`。Prometheus 内置的 `up` 表示抓取是否成功，`ollama_hud_up` 使用当前快照里的 Ollama 连通状态。回放时，该状态来自录制文件。`ollama_hud_replay` 在回放时为 `1`，实时模式下为 `0`。缺少某项硬件指标可能意味着对应计数器不可用。[指标定义](src/metrics.rs)

如果图表只展示实时目标的解码速度，可用任务和实例标签匹配两组时间序列。

```promql
ollama_hud_decode_tokens_per_second{job="ollama-hud"}
  and on (job, instance)
ollama_hud_replay{job="ollama-hud"} == 0
```

## 配置与故障排查

| 命令行选项 | 环境变量 | 默认值或行为 |
| --- | --- | --- |
| `serve --port` | `COCKPIT_PORT` | 默认 `8765`，最多继续检查之后 19 个端口。设为 `0` 时由操作系统分配端口。 |
| `serve --lan` | `COCKPIT_LAN` | 默认关闭，服务只监听本机环回。 |
| `--ollama` | `OLLAMA_HOST` | 实时模式默认为 `127.0.0.1:11434`。只写主机名时，使用 HTTP 和端口 11434。显式提供 HTTP 或 HTTPS URL 而省略端口时，使用对应协议的默认端口。URL 可以包含反向代理路径。 |
| `--log` | `OLLAMA_LOG` | 按系统自动定位。日志重定向后可显式指定可读文件。 |
| `serve --data-dir` | `COCKPIT_DATA_DIR` | 系统本地应用数据目录下的 `ollama-hud` 子目录，无法定位时使用工作目录。 |
| `serve --push-ms` | — | 推送间隔为 `250` ms。 |
| `serve --ui-file` | — | 覆盖网页 HTML。服务也可使用工作目录的 `index.html` 或内嵌界面。 |
| `tui --key` | `COCKPIT_KEY` | 远程局域网服务的访问码。 |

- **座舱已启动，但 Ollama 不可用**。检查 Ollama 服务及配置地址的 `/api/version`。座舱的 `/api/health` 会分别显示引擎与 Ollama 的状态。
- **请求一次后才显示模型**。`/api/ps` 列出的是已驻留模型。刚安装的模型需要先加载。
- **模型元数据可用，但层分配或缓存字段为空**。确认运行器可以被发现，再通过 `--log` 指定正确日志。若 Linux 仅把日志发给 systemd，可用 `journalctl -u ollama` 查看，并在需要解析时提供可读日志文件。
- **手机连接失败**。确认已开启 `--lan`，并且手机能连到终端打印的 IPv4 地址和端口。访客 Wi-Fi 可能隔离设备。
- **查找已保存的试飞**。Rust 服务把实时试飞记录写入数据目录的 `flights.jsonl`。回放会话使用独立的内存记录库。浏览器偏好按站点来源保存。
- **GPU 或功率指标为空**。在推理主机上检查采集器和驱动状态。CPU、模型信息与推理指标仍有可能可用。

## 开发检查

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo build --locked --release
node --test tests/lab.mjs
python tests/audit_lab.py docs/benchmarks/rtx2080-ab.json --with-csv --min-per-group 5
cargo run --locked -- replay-info demo/demo.json
```

| 范围 | 源码 |
| --- | --- |
| 逐请求证据 | [drafts.rs](src/drafts.rs) · [request.rs](src/request.rs) · [proxy.rs](src/proxy.rs) |
| 研究实验室 | [调度、隔离与统计](src/lab) · [离线网页模块](web/lab) · [实验矩阵](tests/run_lab_matrix.py) |
| 命令行、服务与终端 | [cli.rs](src/cli.rs) · [server.rs](src/server.rs) · [tui.rs](src/tui.rs) |
| 采样与运行状态 | [telemetry](src/telemetry) · [log_parser.rs](src/log_parser.rs) · [state.rs](src/state.rs) |
| 试飞记录与回放 | [storage.rs](src/storage.rs) · [recorder.rs](src/recorder.rs) · [demo.json](demo/demo.json) |
| 基准计时、能耗和指标 | [batch.rs](src/batch.rs) · [bench.rs](src/bench.rs) · [energy.rs](src/energy.rs) · [metrics.rs](src/metrics.rs) |
| 网页和发布检查 | [index.html](index.html) · [指南内容](guides.js) · [集成测试](tests/integration.rs) · [CI](.github/workflows/ci.yml) |

[MIT 许可证](LICENSE) © 2026 Jiasheng Fu
