<div align="center">

# ◆ Ollama HUD · Ollama 座舱

**战斗机 HUD 风格的本地大模型实时监控面板 · 现已搭载跨平台 Rust 原生引擎**

*A fighter-jet HUD dashboard, Terminal TUI, flight recorder & benchmark engine for local [Ollama](https://ollama.com) LLMs — powered by Rust.*

<p>
  <a href="https://github.com/FelixJiashengFu/ollama-hud/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/FelixJiashengFu/ollama-hud/ci.yml?branch=main&style=flat-square&logo=githubactions&label=CI" alt="CI"></a>
  <img src="https://img.shields.io/badge/Rust-1.85%2B-dea584?style=flat-square&logo=rust&logoColor=white" alt="Rust 1.85+">
  <img src="https://img.shields.io/badge/Platform-Windows%20%7C%20macOS%20%7C%20Linux-2f9a68?style=flat-square" alt="Cross-Platform">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-5dffa8?style=flat-square" alt="MIT License"></a>
  <a href="https://github.com/FelixJiashengFu/ollama-hud/stargazers"><img src="https://img.shields.io/github/stars/FelixJiashengFu/ollama-hud?style=flat-square&color=ffb627&logo=github" alt="GitHub Stars"></a>
</p>

<p>
  <a href="https://felixjiashengfu.github.io/ollama-hud/"><strong>▶ 在线演示 Live Demo</strong></a> ·
  <a href="https://huggingface.co/spaces/felixfufu723/ollama-hud"><strong>🤗 Hugging Face Space</strong></a> ·
  <a href="#quick-start"><strong>⚡ 快速开始</strong></a> ·
  <a href="#cli-tui"><strong>🖥️ 终端 TUI &amp; CLI</strong></a> ·
  <a href="#prometheus"><strong>📊 Prometheus</strong></a> ·
  <a href="#english"><strong>🌐 English</strong></a>
</p>

</div>

---

![Ollama HUD 桌面端座舱截图](docs/screenshot.png)

> **关于在线演示**：[Live Demo](https://felixjiashengfu.github.io/ollama-hud/) 回放的是作者电脑（RTX 2080 8GB · Ryzen 9 9950X3D · 16GB 内存 · `gemma4:12b-it-qat`）上录制的真实遥测数据。在本机运行 `ollama-hud` 后，即可实时监控你自己的硬件与模型。

<details>
<summary><strong>📱 查看移动端座舱界面（同一 Wi-Fi 扫码即看，内置离线 SVG 二维码）</strong></summary>
<br>
<div align="center">
  <img src="docs/phone.png" alt="Ollama HUD 手机端界面" width="360">
</div>
</details>

---

## 🦀 v0.2 Rust 原生引擎升级亮点

Ollama HUD 现已引入**高性能、零运行时依赖的 Rust 原生引擎**（保留旧版 Deno 脚本作为兼容备选），将启动延迟从 6 秒压到毫秒级，并将座舱从 Windows 扩展到 **Windows / macOS (Apple Silicon Metal) / Linux**：

| 维度 | 🦀 Rust 原生引擎（默认推荐） | 🦕 旧版 Deno + PowerShell（兼容保留） |
| --- | --- | --- |
| **启动时间** | **< 20 ms**（即时就绪） | ~6 秒（PowerShell 编译与计数器预热） |
| **资源占用** | **~10 MB 内存 · < 0.2% CPU** | ~100+ MB 内存（Deno + PowerShell + WMI） |
| **支持平台** | **Windows · macOS (Apple Silicon) · Linux** | 仅 Windows |
| **运行时依赖** | **单二进制文件，内置前端 HTML** | 需安装 Deno 2.x + PowerShell |
| **GPU 遥测** | **NVIDIA (`nvidia-smi`) · Apple Silicon (`IOAccelerator` 免 sudo) · AMD (Linux DRM sysfs)** | 仅 NVIDIA |
| **CPU 功耗** | **Windows PDH RAPL · Linux `powercap` RAPL** | Windows PowerShell RAPL |
| **手机二维码** | **内置原生离线 SVG 二维码（零外网 CDN）** | 需外网加载 cdnjs |
| **高级能力** | **终端 HUD (`tui`) · 基准测试 CLI (`bench`) · 黑匣子录制/回放 · 持久化日志 · Prometheus `/metrics`** | 仅基础 Web SSE 服务 |

---

## 🎯 座舱仪表一览

<table>
<tr>
<td width="50%" valign="top">

### ✈️ 实时飞行仪表
- **HUD 主仪表**：解码速度带（tok/s）、显存高度带（MiB）、上下文航向带；俯仰 = GPU 利用率，横滚 = CPU/GPU 负载差；自动显示当前阶段（加载中 / 预填充 / 解码 / 待命 / 停机）。
- **引擎 · 显卡**：计算/显存控制器利用率、温度、功耗与功率墙、核心/显存频率、风扇、性能档位、PCIe 总线、限频原因；Apple Silicon 免 root 读取 Metal 利用率与统一内存分配。
- **系统 · 处理器与内存**：CPU 总占用与每逻辑核柱图、频率、**RAPL 封装功耗**、**CPU+GPU 总功耗**、内存/提交/交换、硬缺页率，以及 Ollama 各进程实时开销。
- **告警面板**：CPU 分载、显存将满、内存吃紧、换页、过热、降频、上下文将满/截断、即将卸载等 12 路告警灯 + 闪烁式「主警戒 / 主警告」。

</td>
<td width="50%" valign="top">

### 🧪 载荷剖析、试飞与工程观测
- **载荷 · 模型信息**：参数量、稠密 / MoE 架构、量化与平均位宽（bpw）、磁盘/内存占用、注意力头与滑窗结构、原生上下文上限、能力标签。
- **挂载 · 层与缓存分配**：逐层可视化 GPU vs CPU 分布、权重与 KV 缓存（含 SWA / 全局滑窗）位置与精度、推理线程、计算后端（CUDA / Metal / ROCm / Vulkan）、Flash Attention、加载耗时。
- **试飞与跨设备飞行记录**：一键短答 / 巡航 / 长输入 / 代码试飞，支持冷启动；自动捕获终端 `ollama run` 及外部客户端请求；Rust 引擎持久化存储 `flights.jsonl`，电脑与手机共享同一份记录，支持 CSV 导出与模型统计。
- **黑匣子录制与回放**：网页端一键录制并导出**自动脱敏路径**的回放 JSON，随时用 `--replay` 复盘。

</td>
</tr>
</table>

---

## 🏗️ 系统架构

```mermaid
flowchart LR
    subgraph Sources["遥测数据源 Telemetry Sources"]
        O["Ollama API: /api/ps · /show · /tags"]
        S["llama-server: /slots · /props (200ms)"]
        L["Ollama server.log: 层分配 · KV · 精确耗时"]
        G["GPU 采集: nvidia-smi · Apple Metal · AMD DRM"]
        H["OS 原生采样: Win32 PDH · Linux RAPL · macOS Mach"]
    end

    subgraph Core["🦀 Ollama HUD Rust Core (Single Binary)"]
        E["状态汇聚与能耗积分引擎 (梯形 GPU + RAPL)"]
        R["黑匣子录制与回放 (statics 去重 + 路径脱敏)"]
        DB["持久化飞行日志 (flights.jsonl + 统计聚合)"]
    end

    subgraph Outputs["多端呈现与集成"]
        W["✈️ Web 战斗机座舱 (SSE 250ms · 单文件嵌入)"]
        M["📱 手机局域网视图 (访问码 Cookie + 离线 SVG 二维码)"]
        T["🖥️ 终端 HUD TUI (SSH / 无头服务器直连)"]
        P["📊 Prometheus /metrics (Grafana 无缝接入)"]
    end

    O & S & L & G & H --> E
    E <--> R
    E <--> DB
    E --> W & M & T & P
```

---

<a id="quick-start"></a>
## ⚡ 快速开始

### 方式一：一键脚本启动（自动优先使用 Rust 原生引擎）

```bash
git clone https://github.com/FelixJiashengFu/ollama-hud.git
cd ollama-hud
```

- **Windows**：双击 `Start-Cockpit.cmd`（优先使用 `ollama-hud.exe`，若已安装 Rust 会自动编译，无 Rust 时平滑回退到 Deno）。
- **macOS / Linux**：
  ```bash
  ./start-cockpit.sh
  ```

浏览器自动打开 <http://127.0.0.1:8765/>。在终端运行 `ollama run 模型名` 或在座舱里点「**起飞**」，全部仪表立即响应。

### 方式二：通过 Cargo 安装或源码编译

需要 Rust 1.85+（<https://rustup.rs>）：

```bash
# 直接编译运行（开启局域网扫码 + 自动打开浏览器）
cargo run --release -- --open --lan

# 或全局安装为命令行工具
cargo install --path .
ollama-hud --open --lan
```

### 方式三：免编译下载预编译二进制

前往 [GitHub Releases](https://github.com/FelixJiashengFu/ollama-hud/releases) 下载对应平台的单文件压缩包（Windows x64 / macOS Apple Silicon / macOS Intel / Linux x64），解压即可运行，无需安装 Rust 或 Deno。

---

<a id="cli-tui"></a>
## 🖥️ Rust 命令行与终端 TUI 座舱

编译后单个 `ollama-hud` 二进制同时提供 **Web 服务、终端 HUD、基准测试套件与回放分析**四种模式：

### 1. Web 座舱服务（默认）

```bash
# 本机 + 局域网手机扫码 + 自动打开浏览器
ollama-hud --open --lan

# 开启黑匣子录制，退出时自动导出路径脱敏的回放 JSON
ollama-hud --open --record my-flight.json

# 离线回放任意录制文件（无需启动 Ollama 即可体验完整后端与指标）
ollama-hud --open --replay demo/demo.json --replay-speed 1.5
```

### 2. 终端战斗机 HUD（TUI 模式 — SSH / Linux 服务器利器）

```bash
# 本机独立启动终端 HUD（无需浏览器）
ollama-hud tui

# 远程连接局域网里的 GPU 服务器座舱
ollama-hud tui --url http://192.168.1.10:8765 --key <你的访问码>

# 无需安装 Ollama，直接用内置录制数据预览终端 HUD！
ollama-hud tui --replay demo/demo.json
```

> TUI 快捷键：`q` / `Esc` 退出 · `p` / `Space` 暂停画面 · `r` 启停录制 · `↑` / `↓` 滚动飞行记录

### 3. 自动化基准测试套件 (`bench`)

```bash
# 运行全套预设（短答 / 巡航 / 长输入 / 代码），重复 3 轮并导出 JSON 与 CSV 报告
ollama-hud bench --model gemma4:12b-it-qat --repeat 3 --json report.json --csv report.csv

# 测量冷启动加载时间 + 首字延迟（每次自动卸载模型再重新载入）
ollama-hud bench --model qwen3:8b --presets sprint,cruise --cold --ctx 8192
```

自动输出每次试飞的 TTFT、预填速度、解码速度、加载耗时，以及汇总的 **Mean / P50 / P95** 统计指标。

### 4. 回放文件信息速览 (`replay-info`)

```bash
ollama-hud replay-info demo/demo.json
```

---

## 📱 用手机查看（零外网离线二维码）

1. 手机与电脑连接**同一个 Wi-Fi**。
2. 点击桌面仪表盘右上角的「**手机**」，用手机相机或浏览器扫描二维码。
3. Windows 首次开启 `--lan` 遇到防火墙提示时，勾选「专用网络」并允许访问。

- **访问保护**：访问码自动保存在本地 `.cockpit-key`（绝不上传）；扫码一次后自动换取 `HttpOnly` Cookie，后续可直接打开局域网地址。删掉 `.cockpit-key` 重启即可作废旧访问码。
- **完全离线**：Rust 引擎直接通过 `/api/lan` 下发原生 SVG 二维码，不依赖任何第三方 CDN。

---

<a id="prometheus"></a>
## 📊 Prometheus 与 API 接口

Rust 引擎除实时 SSE 外，还暴露完整的观测与集成端点：

| 端点 | 方法 | 用途 |
| --- | --- | --- |
| `/api/stream` | `GET` | 250ms 实时遥测 SSE 事件流 |
| `/api/snapshot` | `GET` | 单次 JSON 快照（适合 Waybar / SketchyBar / 脚本） |
| `/api/history` | `GET` | 最近 10 分钟（600 点）1Hz 历史曲线 |
| `/api/flights` | `GET` / `POST` / `DELETE` | 跨设备持久化飞行日志（`flights.jsonl`） |
| `/api/stats` | `GET` | 按模型汇总的平均/峰值速度、TTFT、能耗与能效 |
| `/api/record/start` · `stop` · `export` | `POST` / `GET` | 黑匣子实时录制控制与脱敏 JSON 导出 |
| `/api/health` | `GET` | 引擎版本、平台、运行时间与链路健康状态 |
| `/metrics` | `GET` | **Prometheus / OpenMetrics 指标端点** |

Prometheus 抓取配置示例：

```yaml
scrape_configs:
  - job_name: "ollama-hud"
    scrape_interval: 2s
    static_configs:
      - targets: ["127.0.0.1:8765"]
```

---

## 📡 数据来源与能耗口径

| 来源 | 采集内容 | 平台 | 频率 |
| --- | --- | --- | --- |
| Ollama `/api/ps` `/api/show` `/api/tags` | 已载入模型、显存占比、驻留倒计时、架构、参数量、量化、许可证 | 全平台 | 1 秒 |
| `llama-server` `/slots` `/props` | **任何客户端**的实时解码速度、上下文占用、预填/解码阶段、上下文截断平移 | 全平台 | 0.2 秒 |
| Ollama `server.log` | GPU/CPU 层分布、权重与 KV 缓存分配和精度、后端、Flash Attention、精确请求耗时与截断 | 全平台自动定位 | 0.5 秒 |
| `nvidia-smi` / Apple `IOAccelerator` / AMD DRM | GPU 利用率、显存、温度、功耗、频率、风扇、PCIe、限频原因 | Win / macOS / Linux | 0.5 秒 |
| Rust 原生系统采样（`sysinfo` + Win32 PDH / Linux RAPL / macOS `vm_stat`） | CPU 总/每核占用与频率、**RAPL 封装功耗**、内存/交换/硬缺页、Ollama 进程开销 | Win / macOS / Linux | 1 秒 |

> **能耗口径**：GPU 能耗采用功耗时间序列的**梯形积分**，CPU 采用硬件 **RAPL 累计能量计数器**，并非粗略的“瞬时功率 × 时间”。总功耗 = CPU 封装 + 显卡板卡，不含主板、内存、硬盘、风扇及电源转换损耗。

---

## 🔒 隐私承诺

全部采集、计算、二维码生成与持久化均**完全在本地运行**，不向任何服务器上传遥测数据。Rust 模式下连手机二维码也由本地直接生成 SVG（零外部 CDN 请求）；网页仅在打开时可选请求一次 GitHub API 显示 Star 数。导出黑匣子回放文件时，引擎会自动将路径中的本机用户名替换为 `you`。

---

## ⚙️ 环境变量与项目结构

常用环境变量：`COCKPIT_PORT`（默认 `8765`，被占用时自动顺延）、`OLLAMA_HOST`（默认 `127.0.0.1:11434`）、`OLLAMA_LOG`、`COCKPIT_LAN=1`、`COCKPIT_DATA_DIR`。

```text
ollama-hud/
├── Cargo.toml                 # Rust 工程配置（edition 2024）
├── src/
│   ├── main.rs                # 入口与子命令调度（serve / tui / bench / replay-info）
│   ├── server.rs              # Axum HTTP / SSE / 反向代理 / LAN 鉴权 / API
│   ├── tui.rs                 # Ratatui 终端战斗机 HUD
│   ├── bench.rs               # 自动化试飞基准测试 CLI
│   ├── recorder.rs            # 黑匣子录制（去重+脱敏）与离线回放驱动
│   ├── metrics.rs             # Prometheus /metrics 导出器
│   ├── storage.rs             # flights.jsonl 持久化与模型统计聚合
│   ├── log_parser.rs          # Ollama server.log 增量流式解析器
│   ├── energy.rs              # GPU 梯形积分 + CPU RAPL 能耗追踪器
│   ├── auth.rs                # 访问码管理、网卡排序与离线 SVG 二维码
│   └── telemetry/             # Ollama API / 多厂商 GPU / 跨平台系统采样
├── index.html                 # 战斗机 Web 座舱（单文件，自动嵌入二进制，离线自动演示）
├── demo/demo.json             # 在线演示与 TUI 预览使用的脱敏真实录制数据
├── Start-Cockpit.cmd          # Windows 一键启动（Rust 优先，自动兼容 Deno）
├── start-cockpit.sh           # macOS / Linux 一键启动
├── server.ts & sampler.ps1    # 保留的旧版 Deno + PowerShell 兼容实现
└── .github/workflows/         # 跨平台 CI 与自动 Release 构建工作流
```

---

<a id="english"></a>
## English

**Ollama HUD** is a fighter-jet style real-time telemetry cockpit for local LLMs running in [Ollama](https://ollama.com). Now powered by a **native cross-platform Rust engine** (Windows, macOS Apple Silicon, Linux) with sub-20ms startup, ~10 MB RAM footprint, embedded Web UI, Terminal TUI, benchmark CLI, flight recorder/replay, and Prometheus metrics.

### Highlights
- **Real-time Fighter-Jet Cockpit (Web & Terminal TUI)**: live decode speed (`tok/s`), TTFT, prefill speed, VRAM/RAM, per-layer GPU vs CPU offload strip, KV-cache sizing & precision, GPU & RAPL CPU power, per-request energy (`J`) & efficiency (`tok/J`), context truncation, hard page faults, and 12 cockpit warning annunciators.
- **Tracks Every Client**: captures not only built-in test flights but also terminal `ollama run` and third-party API requests via the `llama-server` `/slots` endpoint and `server.log`.
- **Cross-Platform Hardware Telemetry**: NVIDIA (`nvidia-smi`), Apple Silicon Metal (`IOAccelerator`, rootless), AMD Linux DRM (`sysfs`), Windows Win32/PDH RAPL, and Linux `powercap` RAPL.
- **Built-in Engineering Tools**:
  - `ollama-hud --open --lan` — single-binary web server with offline SVG QR phone pairing.
  - `ollama-hud tui` — terminal HUD (`--url` for remote SSH/LAN rigs, `--replay demo/demo.json` for instant preview).
  - `ollama-hud bench --model <name> --cold --repeat 3 --json out.json` — automated benchmark suite with P50/P95 stats.
  - `ollama-hud --record flight.json` / `--replay flight.json` — sanitized black-box recorder & offline replayer.
  - `GET /metrics` — Prometheus / OpenMetrics exporter for Grafana dashboards.
- **Live Static Demo**: <https://felixjiashengfu.github.io/ollama-hud/> · [Hugging Face Space](https://huggingface.co/spaces/felixfufu723/ollama-hud)

---

## 📄 许可证 License

[MIT](LICENSE) © 2026 Jiasheng Fu
