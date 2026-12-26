# Ollama HUD Desktop

**macOS (Apple Silicon / Intel), Windows x64, Linux x64** · [v0.6.0 release](https://github.com/FelixJiashengFu/ollama-hud/releases/tag/v0.6.0) · [中文说明](#桌面版)

Ollama HUD Desktop runs the Rust engine in an app window. You can use the bundled replay immediately, with no browser, terminal or model server. For live inference, connect to Ollama on this machine or choose a local model library. The app does not automatically download a model.

## Get the app

Download the archive for your platform. Check its SHA-256 against [the release checksum file](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/SHA256SUMS.txt) and extract it.

| Platform | Download | Launch |
| --- | --- | --- |
| Windows x64 | [ZIP](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-desktop-0.6.0-win32-x64.zip) | Run **Ollama HUD.exe** inside the extracted folder. |
| macOS Apple Silicon | [ZIP](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-desktop-0.6.0-darwin-arm64.zip) | Open **Ollama HUD.app**. |
| macOS Intel | [ZIP](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-desktop-0.6.0-darwin-x64.zip) | Open **Ollama HUD.app**. |
| Linux x64 | [tar.gz](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/ollama-hud-desktop-0.6.0-linux-x64.tar.gz) | Run **ollama-hud-desktop** on a graphical desktop. |

These are community builds. macOS packages have an ad-hoc signature without Apple notarization. Windows builds have no Authenticode signature. Check provenance before running.

## Choose an engine

Use **Research Lab** or **Alt+L** for per-request evidence, paired experiments and reports. Run the packaged executable with `--research` to open the analysis view directly. In offline replay, select **Batch planner · Apple M2** in Research Lab to compare 1, 20 and 100 requests. The RTX 2080 studies remain available. Live experiments use separate, local engines, irrespective of the dashboard's own speculative mode. [Study guide and resource limits](../docs/research-lab.md)

The app keeps Lab experiments in `records/experiments-v1` under its user data directory across attach, local and speculative modes. Switching engines can interrupt a study. Reopen Experiments, inspect the partial results, then resume or clone. A resumed study rechecks the model and environment first. PNG, SVG and offline HTML reports use the same save dialog as JSON and CSV. No chart code is fetched from a CDN.

- **Running Ollama** connects to `127.0.0.1:11434`. The app only owns the HUD it starts. You can keep your other Ollama clients open.
- **Local engine** starts its own loopback Ollama instance with four model slots. **Speculative** also requests experimental N-gram drafts. See the layer panel for runner confirmation. The two modes use an installed Ollama executable and an existing model store. On a Mac, install Ollama in Applications or use a standard Homebrew path. On Windows use the default Ollama install location. On Linux place the executable in `/usr/bin`, `/usr/local/bin` or `~/.local/bin`.
- **Choose model folder** selects a directory containing Ollama's `manifests` and `blobs`. Use **Engine → Restore default model folder** to switch back. The default is `OLLAMA_MODELS` or `~/.ollama/models` for the standard package.
- **Offline replay** starts a dedicated Rust server and plays the Gemma recording with generation disabled.

Finish ongoing requests and export any results you need before changing modes, restarting or quitting. Switching engines closes the previous session. Each private engine uses its own temporary logs. The app saves your language, layout, mode and selected library path in its profile. The desktop UI runs in a sandboxed view and uses only loopback services. External HTTPS links open in the default browser.

Desktop uses the same local `records` directory for its attached and private engines. It keeps experiment data and the latest 500 flight summaries, including per-request draft evidence. Flight summaries exclude prompt and answer text. Raw inference logs stay in the private engine's temporary folder. Replay uses its own read-only history.

## Build locally

**View → Open Research Lab in browser** (Ctrl/Cmd+Shift+L) opens a second view on this app's loopback listener. Both views share one queue. The optional flags `--local-engine --research --open-browser` start a local engine and open both interfaces. Closing Desktop or switching its engine closes that listener. To keep the browser service independent, run `ollama-hud serve --open` separately.

Use Rust 1.88+, Node 24 and npm. The desktop project has its own locked build dependencies. The packaged app runs without a separate Node installation.

To launch a private drafting engine for this session, add `--local-engine --speculative --research --open-browser`. The last flag opens a browser tab on the same loopback service. The override does not change the saved engine mode. The Lab still verifies actual runner initialization in its independent tests. Offline package checks exercise the primary workload chart, the fixed-context input sweep, the formatting comparison and the exact-task filter.

```sh
cargo build --locked --release
cd desktop
npm ci --ignore-scripts
npm test
npm run package
```

The build downloads the pinned Electron archive and checks its SHA-256. Find the unpacked app under `desktop/out` and the archive under `desktop/dist`. When cross-compiling Intel macOS on Apple Silicon, build the Rust target first and supply `--arch x64 --hud ../target/x86_64-apple-darwin/release/ollama-hud` after `npm run package --`.

For a private, offline Apple Silicon build you can pass `--no-archive --local-runtime /absolute/path`. Supply a clean, trusted directory containing `ollama-bin/` (Ollama and its companion libraries), `models/`, `OLLAMA-LICENSE` and `QWEN-LICENSE`. This copies the whole supplied library into the app, then initializes a writable model store on first use. Keep personal runtime files out of Git and review redistribution rights separately. The CI workflow never includes private runtimes.

## 桌面版

「显示 → 在浏览器中打开研究实验室」或 Ctrl/Cmd+Shift+L 可以从桌面端打开同一服务的网页视图，共用一个队列。`--local-engine --research --open-browser` 会启动独立本机引擎并打开两个界面。加 `--speculative` 可在本次启动时请求 N-gram 投机，不会改写默认引擎选择。实际启用状态以运行器证据为准。退出桌面端或切换引擎会关闭该监听端口。若需要独立常驻的网页服务，可单独运行 `ollama-hud serve --open`。

点击「研究实验室」或按 **Alt+L** 查看逐请求草稿、配对耗时、模型对比与实验报告。启动程序时附加 `--research` 可以直接进入分析页面。离线回放中选择「批次规划 · Apple M2」可比较 1、20、100 条的建议，也可查看真实 RTX 2080 配对样本。实时实验使用隔离引擎，和正在监控的服务分开。[实验指南与安全限制](../docs/research-lab.md#研究实验室)

桌面端将实验保存在应用数据目录的 `records/experiments-v1` 中。连接现有服务、本机引擎和投机解码三种模式共用实验记录。切换引擎可能中断实验，可在「实验历史」中恢复或克隆。JSON、CSV、SVG、PNG 和独立 HTML 报告都通过本机保存对话框导出。

从[下载表](#get-the-app)选择对应架构的压缩包。按 [SHA256SUMS.txt](https://github.com/FelixJiashengFu/ollama-hud/releases/download/v0.6.0/SHA256SUMS.txt) 核验后解压运行。Mac 打开 **Ollama HUD.app**，Windows 在完整文件夹里启动 **Ollama HUD.exe**，Linux 启动 **ollama-hud-desktop**。Mac 使用本地临时签名，未经 Apple 公证。Windows 包没有 Authenticode 签名。请先核对来源。

窗口顶部可切换四种模式。离线回放无需 Ollama。已有服务模式连接本机 11434 端口，关闭 App 时会保留该服务。本机引擎和投机解码模式会启动独立的 Ollama 进程，标准包需要另装 Ollama 和模型。可选择含 `manifests` 和 `blobs` 的模型目录。投机解码需运行器支持，建议在「模型层与缓存分配」查看是否生效。

切换模式、重启或退出前，请先导出需要保留的结果。App 会记住界面语言、布局、模式和所选模型库路径。独立模式使用临时日志。桌面版和命令行版均可从 [v0.6.0 发布页](https://github.com/FelixJiashengFu/ollama-hud/releases/tag/v0.6.0)下载。
