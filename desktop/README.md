# Ollama HUD Desktop

**macOS (Apple Silicon / Intel), Windows x64, Linux x64** · [Desktop builds](https://github.com/FelixJiashengFu/ollama-hud/actions/workflows/desktop.yml) · [中文说明](#桌面版)

Ollama HUD Desktop runs the Rust engine in an app window. You can use the bundled replay immediately, with no browser, terminal or model server. For live inference, connect to Ollama on this machine or choose a local model library. The app does not automatically download a model.

## Get the app

Open the latest successful **Desktop** workflow on `main` and download the artifact for your platform. GitHub requires a signed-in account for Actions artifacts. Extract the outer zip, check the inner archive against `SHA256SUMS.txt`, then extract the archive.

| Platform | Artifact suffix | Launch |
| --- | --- | --- |
| Apple Silicon | `aarch64-apple-darwin` | Move **Ollama HUD.app** to Applications and open it. |
| Intel Mac | `x86_64-apple-darwin` | Move **Ollama HUD.app** to Applications and open it. |
| Windows x64 | `x86_64-pc-windows-msvc` | Run **Ollama HUD.exe** inside its extracted folder. Keep the other files alongside it. |
| Linux x64 | `x86_64-unknown-linux-gnu` | Extract the tarball and launch **ollama-hud-desktop** in its folder on a graphical desktop with GTK and Chromium dependencies. |

These are community builds. macOS packages have an ad-hoc signature without Apple notarization. Windows builds have no Authenticode signature. Check provenance before running. The v0.4.0 CLI release predates this desktop client.

## Choose an engine

- **Running Ollama** connects to `127.0.0.1:11434`. The app only owns the HUD it starts. You can keep your other Ollama clients open.
- **Local engine** starts its own loopback Ollama instance with four model slots. **Speculative** also requests experimental N-gram drafts. See the layer panel for runner confirmation. The two modes use an installed Ollama executable and an existing model store. On a Mac, install Ollama in Applications or use a standard Homebrew path. On Windows use the default Ollama install location. On Linux place the executable in `/usr/bin`, `/usr/local/bin` or `~/.local/bin`.
- **Choose model folder** selects a directory containing Ollama's `manifests` and `blobs`. Use **Engine → Restore default model folder** to switch back. The default is `OLLAMA_MODELS` or `~/.ollama/models` for the standard package.
- **Offline replay** starts a dedicated Rust server and plays the Gemma recording with generation disabled.

Finish ongoing requests and export any results you need before changing modes, restarting or quitting. Switching engines closes the previous session. Each private engine uses its own temporary logs. The app saves your language, layout, mode and selected library path in its profile. The desktop UI runs in a sandboxed view and uses only loopback services. External HTTPS links open in the default browser.

## Build locally

Use Rust 1.88+, Node 24 and npm. The desktop project has its own locked build dependencies. The packaged app runs without a separate Node installation.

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

从 [Desktop 构建页](https://github.com/FelixJiashengFu/ollama-hud/actions/workflows/desktop.yml) 选择最近成功的 `main` 任务，登录 GitHub 后下载对应架构的产物。先解压外层 ZIP，按 `SHA256SUMS.txt` 校验内部压缩包，再解压运行。Mac 打开 **Ollama HUD.app**，Windows 在完整文件夹里启动 **Ollama HUD.exe**，Linux 启动 **ollama-hud-desktop**。Mac 使用本地临时签名，未经 Apple 公证。Windows 包没有 Authenticode 签名。请先核对来源。

窗口顶部可切换四种模式。离线回放无需 Ollama。已有服务模式连接本机 11434 端口，关闭 App 时会保留该服务。本机引擎和投机解码模式会启动独立的 Ollama 进程，标准包需要另装 Ollama 和模型。可选择含 `manifests` 和 `blobs` 的模型目录。投机解码需运行器支持，建议在「模型层与缓存分配」查看是否生效。

切换模式、重启或退出前，请先导出需要保留的结果。App 会记住界面语言、布局、模式和所选模型库路径。独立模式使用临时日志。桌面版与 v0.4.0 命令行发布包分开构建。
