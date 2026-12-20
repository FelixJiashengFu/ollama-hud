use std::collections::VecDeque;
use std::io::{self, IsTerminal};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use chrono::{Local, TimeZone, Utc};
use crossterm::cursor::Show;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use futures_util::StreamExt;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Gauge, Paragraph, Row, Sparkline, Table, Wrap};
use ratatui::{Frame, Terminal};
use reqwest::header::{COOKIE, HeaderValue};
use tokio::sync::watch;
use tokio::time::{sleep, timeout};

use crate::cli::{TuiArgs, TuiLanguage, TuiView, default_log_path, parse_ollama_host};
use crate::drafts::DraftStats;
use crate::models::{RunnerView, Snapshot, TaskInfo};
use crate::recorder::LoadedRecording;
use crate::state::AppState;
use crate::storage::FlightStore;
use crate::telemetry::{spawn_live_collectors, spawn_replay_driver};

const C_HUD: Color = Color::Rgb(93, 255, 168);
const C_DIM: Color = Color::Rgb(47, 154, 104);
const C_MUTED: Color = Color::Rgb(111, 165, 139);
const C_CYAN: Color = Color::Rgb(89, 227, 255);
const C_AMBER: Color = Color::Rgb(255, 182, 39);
const C_RED: Color = Color::Rgb(255, 77, 77);
const C_MAGENTA: Color = Color::Rgb(255, 122, 217);
const C_GAUGE: Color = Color::Rgb(8, 24, 20);
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
const REMOTE_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_SSE_LINE: usize = 4 * 1024 * 1024;

impl TuiLanguage {
    fn text<'a>(self, en: &'a str, zh: &'a str) -> &'a str {
        match self {
            Self::En => en,
            Self::Zh => zh,
        }
    }
}

impl TuiView {
    fn next(self) -> Self {
        match self {
            Self::Cockpit => Self::Focus,
            Self::Focus => Self::FlightLog,
            Self::FlightLog => Self::Drafts,
            Self::Drafts => Self::Cockpit,
        }
    }

    fn label(self, lang: TuiLanguage) -> &'static str {
        match self {
            Self::Cockpit => lang.text("Cockpit", "综合座舱"),
            Self::Focus => lang.text("Inference", "推理专注"),
            Self::FlightLog => lang.text("Flight log", "飞行日志"),
            Self::Drafts => lang.text("Drafts", "草稿统计"),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum RemoteStatus {
    #[default]
    Connecting,
    Connected,
    Disconnected,
    Unauthorized,
}

#[derive(Default)]
struct RemoteFeed {
    snapshot: Option<Snapshot>,
    status: RemoteStatus,
}

enum Source {
    Local(Arc<AppState>),
    Remote(watch::Receiver<RemoteFeed>),
}

struct RestoreTerminal;

impl Drop for RestoreTerminal {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, Show);
    }
}

pub async fn run_tui(args: TuiArgs) -> Result<()> {
    ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        args.lang.text(
            "The terminal dashboard requires an interactive terminal",
            "终端面板需要交互式终端"
        )
    );
    let source = if let Some(url) = &args.url {
        let url = reqwest::Url::parse(url).context(args.lang.text(
            "Provide a complete HTTP(S) server URL",
            "请提供完整的 HTTP(S) 服务器 URL",
        ))?;
        ensure!(
            matches!(url.scheme(), "http" | "https")
                && url.host().is_some()
                && url.query().is_none()
                && url.fragment().is_none()
                && url.username().is_empty()
                && url.password().is_none(),
            args.lang.text(
                "The server URL must use HTTP(S) without credentials, a query or a fragment",
                "服务器 URL 必须使用 HTTP(S)，且不能包含凭据、查询参数或片段"
            )
        );
        let stream_url = format!("{}/api/stream", url.as_str().trim_end_matches('/'));
        let cookie = args
            .key
            .as_deref()
            .map(|k| HeaderValue::from_str(&format!("cockpit_key={k}")))
            .transpose()
            .context(
                args.lang
                    .text("Invalid LAN access key", "局域网访问密钥无效"),
            )?;
        let (tx, rx) = watch::channel(RemoteFeed::default());
        tokio::spawn(stream_remote_sse(stream_url, cookie, tx));
        Source::Remote(rx)
    } else {
        let recording = args
            .replay
            .as_deref()
            .map(LoadedRecording::from_file)
            .transpose()?;
        let ollama_url = if recording.is_some() {
            String::new()
        } else {
            parse_ollama_host(&args.ollama)?
        };
        let st = AppState::new(
            ollama_url,
            args.log.unwrap_or_else(default_log_path),
            false,
            String::new(),
            String::new(),
            recording.is_some(),
            FlightStore::in_memory(),
        );
        if let Some(recording) = recording {
            spawn_replay_driver(st.clone(), recording, args.replay_speed, 200);
        } else {
            if args.record.is_some() {
                st.inner
                    .write()
                    .expect("state lock")
                    .recorder
                    .start(Utc::now().timestamp_millis());
            }
            spawn_live_collectors(st.clone(), 200);
        }
        Source::Local(st)
    };

    enable_raw_mode()?;
    let _restore = RestoreTerminal;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout))?;

    let mut recording_pending = args.record.is_some();
    let result = tui_loop(
        &mut terminal,
        &source,
        args.fps,
        args.lang,
        args.view,
        args.record.as_deref(),
        &mut recording_pending,
    );
    if recording_pending && let (Source::Local(st), Some(path)) = (&source, args.record.as_deref())
    {
        st.save_recording(path)?;
    }
    result
}

async fn stream_remote_sse(
    stream_url: String,
    cookie: Option<HeaderValue>,
    tx: watch::Sender<RemoteFeed>,
) {
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    else {
        tx.send_modify(|feed| feed.status = RemoteStatus::Disconnected);
        return;
    };

    while !tx.is_closed() {
        let mut request = client.get(&stream_url);
        if let Some(cookie) = &cookie {
            request = request.header(COOKIE, cookie);
        }
        match timeout(REMOTE_TIMEOUT, request.send()).await {
            Ok(Ok(resp)) if resp.status().is_success() => {
                let mut stream = resp.bytes_stream();
                let mut pending = Vec::new();
                while let Ok(Some(Ok(chunk))) = timeout(REMOTE_TIMEOUT, stream.next()).await {
                    pending.extend_from_slice(&chunk);
                    let mut consumed = 0;
                    while let Some(line_end) = pending[consumed..].iter().position(|&b| b == b'\n')
                    {
                        let line = &pending[consumed..consumed + line_end];
                        if let Some(snapshot) = parse_sse_snapshot(line) {
                            let _ = tx.send(RemoteFeed {
                                snapshot: Some(snapshot),
                                status: RemoteStatus::Connected,
                            });
                        }
                        consumed += line_end + 1;
                    }
                    pending.drain(..consumed);
                    if pending.len() > MAX_SSE_LINE || tx.is_closed() {
                        break;
                    }
                }
                tx.send_modify(|feed| feed.status = RemoteStatus::Disconnected);
            }
            Ok(Ok(resp)) if matches!(resp.status().as_u16(), 401 | 403) => {
                tx.send_modify(|feed| feed.status = RemoteStatus::Unauthorized);
            }
            _ => tx.send_modify(|feed| feed.status = RemoteStatus::Disconnected),
        }
        sleep(Duration::from_secs(2)).await;
    }
}

fn parse_sse_snapshot(line: &[u8]) -> Option<Snapshot> {
    if line.len() > MAX_SSE_LINE {
        return None;
    }
    let data = line.strip_prefix(b"data:")?;
    serde_json::from_slice(data).ok()
}

fn active_runner(snap: &Snapshot) -> Option<&RunnerView> {
    snap.active_pid
        .and_then(|pid| snap.runners.iter().find(|runner| runner.pid == pid))
        .or_else(|| snap.runners.iter().find(|runner| runner.processing))
        .or_else(|| snap.runners.first())
}

enum Notice {
    Saved(usize),
    SaveError(String),
}

struct Screen {
    lang: TuiLanguage,
    view: TuiView,
    paused: bool,
    log_scroll: usize,
    spark: VecDeque<u64>,
    remote_status: Option<RemoteStatus>,
    notice: Option<Notice>,
    can_record: bool,
    recording_pending: bool,
    recording_active: bool,
}

fn tui_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    source: &Source,
    fps: u64,
    lang: TuiLanguage,
    view: TuiView,
    record: Option<&Path>,
    recording_pending: &mut bool,
) -> Result<()> {
    let tick = Duration::from_millis((1000 / fps.clamp(2, 30)).max(33));
    let mut screen = Screen {
        lang,
        view,
        paused: false,
        log_scroll: 0,
        spark: VecDeque::with_capacity(120),
        remote_status: None,
        notice: None,
        can_record: record.is_some(),
        recording_pending: *recording_pending,
        recording_active: *recording_pending,
    };
    let mut snap = Snapshot::default();
    let mut last_sample = None;
    let mut last_epoch = None;

    loop {
        let candidate = match source {
            Source::Local(st) if !screen.paused => Some(st.build_snapshot()),
            Source::Local(_) => None,
            Source::Remote(remote) => {
                let feed = remote.borrow();
                screen.remote_status = Some(feed.status);
                if screen.paused {
                    None
                } else {
                    feed.snapshot.clone()
                }
            }
        };
        if let Some(candidate) = candidate {
            let epoch = candidate
                .engine
                .as_ref()
                .and_then(|e| e.playback.map(|p| p.epoch));
            if last_epoch != epoch || candidate.t < snap.t {
                screen.spark.clear();
                last_sample = None;
                last_epoch = epoch;
            }
            if let Some(point) = &candidate.hist
                && last_sample != Some(point.t)
            {
                last_sample = Some(point.t);
                if screen.spark.len() == 120 {
                    screen.spark.pop_front();
                }
                screen.spark.push_back((point.tps * 10.0).round() as u64);
            }
            snap = candidate;
        }
        if let Source::Local(st) = source
            && screen.can_record
        {
            screen.recording_active = st.inner.read().expect("state lock").recorder.is_active();
        }
        let count = if screen.view == TuiView::Drafts {
            snap.runners.iter().map(|r| r.recent_tasks.len()).sum()
        } else {
            snap.sorties.len()
        };
        screen.log_scroll = screen.log_scroll.min(count.saturating_sub(1));
        terminal.draw(|f| draw_ui(f, &snap, &mut screen))?;

        if event::poll(tick)?
            && let Event::Key(k) = event::read()?
            && k.kind != KeyEventKind::Release
        {
            match k.code {
                KeyCode::Char('q' | 'Q') | KeyCode::Esc => break,
                KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => break,
                KeyCode::Char('p' | 'P' | ' ') if k.kind == KeyEventKind::Press => {
                    screen.paused = !screen.paused;
                }
                KeyCode::Tab if k.kind == KeyEventKind::Press => {
                    screen.view = screen.view.next();
                    screen.log_scroll = 0;
                }
                KeyCode::Char('l' | 'L') if k.kind == KeyEventKind::Press => {
                    screen.lang = match screen.lang {
                        TuiLanguage::En => TuiLanguage::Zh,
                        TuiLanguage::Zh => TuiLanguage::En,
                    };
                }
                KeyCode::Char('r' | 'R') if k.kind == KeyEventKind::Press => {
                    if let (Source::Local(st), Some(path)) = (source, record) {
                        if screen.recording_pending {
                            screen.notice = Some(match st.save_recording(path) {
                                Ok(frames) => {
                                    screen.recording_pending = false;
                                    Notice::Saved(frames)
                                }
                                Err(err) => Notice::SaveError(err.to_string()),
                            });
                        } else {
                            st.inner
                                .write()
                                .expect("state lock")
                                .recorder
                                .start(Utc::now().timestamp_millis());
                            screen.recording_pending = true;
                            screen.notice = None;
                        }
                        *recording_pending = screen.recording_pending;
                    }
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    screen.log_scroll = screen.log_scroll.saturating_add(1);
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    screen.log_scroll = screen.log_scroll.saturating_sub(1);
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn draw_ui(f: &mut Frame, snap: &Snapshot, screen: &mut Screen) {
    let lang = screen.lang;
    let area = f.area();
    let body = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(1),
        Constraint::Length(if area.width >= 90 { 2 } else { 3 }),
    ])
    .split(area);
    draw_header(f, body[0], snap, screen);

    match screen.view {
        TuiView::Cockpit if area.width >= 100 && body[1].height >= 22 => {
            let rows =
                Layout::vertical([Constraint::Min(14), Constraint::Length(8)]).split(body[1]);
            let deck = Layout::horizontal([
                Constraint::Percentage(30),
                Constraint::Percentage(40),
                Constraint::Percentage(30),
            ])
            .split(rows[0]);
            draw_gpu_panel(f, deck[0], snap, lang);
            draw_hud_center(f, deck[1], snap, screen.spark.make_contiguous(), lang);
            draw_sys_panel(f, deck[2], snap, lang);
            draw_flight_log(f, rows[1], snap, screen.log_scroll, lang);
        }
        TuiView::Cockpit if body[1].height >= 18 => {
            let rows = Layout::vertical([Constraint::Min(9), Constraint::Length(9)]).split(body[1]);
            let hardware = Layout::horizontal([Constraint::Percentage(50); 2]).split(rows[1]);
            draw_hud_center(f, rows[0], snap, screen.spark.make_contiguous(), lang);
            draw_gpu_panel(f, hardware[0], snap, lang);
            draw_sys_panel(f, hardware[1], snap, lang);
        }
        TuiView::Cockpit | TuiView::Focus => {
            draw_hud_center(f, body[1], snap, screen.spark.make_contiguous(), lang);
        }
        TuiView::FlightLog => draw_flight_log(f, body[1], snap, screen.log_scroll, lang),
        TuiView::Drafts => draw_draft_log(f, body[1], snap, screen.log_scroll, lang),
    }

    let mut shortcuts = format!(
        " {}  {}  {}  {}",
        lang.text("[Q] Quit", "[Q] 退出"),
        lang.text("[P] Pause", "[P] 暂停"),
        lang.text("[L] 中文", "[L] English"),
        lang.text("[Tab] Layout", "[Tab] 布局"),
    );
    if matches!(screen.view, TuiView::FlightLog | TuiView::Drafts) {
        shortcuts.push_str(lang.text("  [↑/↓] Scroll", "  [↑/↓] 滚动"));
    }
    if screen.can_record {
        shortcuts.push_str(if screen.recording_pending {
            lang.text("  [R] Save", "  [R] 保存")
        } else {
            lang.text("  [R] Record", "  [R] 录制")
        });
    }

    let (message, color) = match &screen.notice {
        Some(Notice::Saved(frames)) => (
            format!(" {} {frames}", lang.text("Saved frames", "已保存帧数")),
            C_HUD,
        ),
        Some(Notice::SaveError(error)) => (
            format!(" {} {error}", lang.text("Could not save", "保存失败")),
            C_RED,
        ),
        None if screen.recording_active => {
            (lang.text(" ● Recording", " ● 正在录制").to_owned(), C_RED)
        }
        None if screen.recording_pending => (
            lang.text(
                " Recording limit reached · press R to save",
                " 已达到录制上限 · 按 R 保存",
            )
            .to_owned(),
            C_AMBER,
        ),
        None if screen.remote_status == Some(RemoteStatus::Connected)
            && snap.engine.as_ref().is_some_and(|e| e.recording.active) =>
        {
            (
                lang.text(" ● Server recording", " ● 服务端正在录制")
                    .to_owned(),
                C_RED,
            )
        }
        None => (" ".to_owned(), C_MUTED),
    };
    f.render_widget(
        Paragraph::new(vec![
            Line::styled(shortcuts, Style::default().fg(C_MUTED)),
            Line::styled(message, Style::default().fg(color)),
        ])
        .wrap(Wrap { trim: true }),
        body[2],
    );
}

fn draw_header(f: &mut Frame, area: Rect, snap: &Snapshot, screen: &Screen) {
    let lang = screen.lang;
    let runner = active_runner(snap);
    let phase = match screen.remote_status {
        Some(RemoteStatus::Connecting) => (lang.text("Connecting to HUD", "正在连接座舱"), C_AMBER),
        Some(RemoteStatus::Disconnected) => {
            (lang.text("HUD disconnected", "座舱连接已断开"), C_RED)
        }
        Some(RemoteStatus::Unauthorized) => {
            (lang.text("Check LAN key", "请检查局域网访问密钥"), C_AMBER)
        }
        _ if !snap.link.ok => (lang.text("Ollama offline", "Ollama 未连接"), C_RED),
        _ if runner.is_some_and(|r| r.processing && r.phase == "decode") => {
            (lang.text("Decoding", "正在解码"), C_HUD)
        }
        _ if runner.is_some_and(|r| r.processing) => (lang.text("Prefill", "正在预填充"), C_CYAN),
        _ if !snap.models.is_empty() && runner.is_none_or(|r| !r.slot_ok) => {
            (lang.text("No runner timing", "推理进程遥测不可用"), C_AMBER)
        }
        _ if !snap.models.is_empty() => (lang.text("Idle", "空闲"), C_DIM),
        _ => (lang.text("No model loaded", "未加载模型"), C_MUTED),
    };
    let model = match snap.models.as_slice() {
        [model] => model
            .get("name")
            .or_else(|| model.get("model"))
            .and_then(|v| v.as_str())
            .unwrap_or("—")
            .to_owned(),
        [] => "—".to_owned(),
        models => format!(
            "{} {}",
            lang.text("Loaded models", "已加载模型数"),
            models.len()
        ),
    };
    let mode = if snap.engine.as_ref().is_some_and(|e| e.replay) {
        lang.text(" · Replay", " · 回放")
    } else if screen.remote_status.is_some() {
        lang.text(" · Remote HUD", " · 远程座舱")
    } else {
        ""
    };
    let pause = if screen.paused {
        lang.text(" · Display paused", " · 显示已暂停")
    } else {
        ""
    };
    let line = Line::from(vec![
        Span::styled(
            format!(" Ollama HUD · {} ", screen.view.label(lang)),
            Style::default().fg(C_HUD).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("│ {}", phase.0), Style::default().fg(phase.1)),
        Span::styled(format!("{mode}{pause}"), Style::default().fg(C_AMBER)),
        Span::raw(format!(" · {model}")),
    ]);

    f.render_widget(
        Paragraph::new(line).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(C_DIM)),
        ),
        area,
    );
}

fn panel(title: String, color: Color) -> Block<'static> {
    Block::default()
        .title(Span::styled(
            title,
            Style::default().fg(C_HUD).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(color))
}

fn measure(label: &str, value: String, color: Color) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{label}  "), Style::default().fg(C_MUTED)),
        Span::styled(value, Style::default().fg(color)),
    ])
}

fn gauge(f: &mut Frame, area: Rect, label: String, reading: Option<f64>, color: Color) {
    if let Some(ratio) = reading.filter(|v| v.is_finite()) {
        f.render_widget(
            Gauge::default()
                .gauge_style(Style::default().fg(color).bg(C_GAUGE))
                .ratio(ratio.clamp(0.0, 1.0))
                .label(label),
            area,
        );
    } else {
        f.render_widget(
            Paragraph::new(label).style(Style::default().fg(C_MUTED)),
            area,
        );
    }
}

fn draw_gpu_panel(f: &mut Frame, area: Rect, snap: &Snapshot, lang: TuiLanguage) {
    let g = snap.gpus.first();
    let block = panel(
        format!(
            " GPU · {} ",
            g.and_then(|x| x.name.as_deref()).unwrap_or("—")
        ),
        C_DIM,
    );
    let inner = block.inner(area);
    f.render_widget(block, area);

    let Some(gpu) = g else {
        f.render_widget(
            Paragraph::new(lang.text("GPU telemetry unavailable", "GPU 遥测不可用"))
                .style(Style::default().fg(C_MUTED))
                .wrap(Wrap { trim: true }),
            inner,
        );
        return;
    };

    let rows = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(2),
        Constraint::Min(1),
    ])
    .split(inner);

    gauge(
        f,
        rows[0],
        format!(
            "{} {}",
            lang.text("Compute", "计算利用率"),
            gpu.util
                .map_or_else(|| "—".into(), |util| format!("{util:.0}%")),
        ),
        gpu.util.map(|util| util / 100.0),
        C_CYAN,
    );

    let memory_label = if gpu.vendor.as_deref() == Some("apple") {
        lang.text("Shared GPU memory", "GPU 共享内存")
    } else {
        lang.text("VRAM", "显存")
    };
    let memory = gpu
        .mem_used
        .zip(gpu.mem_total)
        .filter(|(_, total)| *total > 0.0);
    gauge(
        f,
        rows[1],
        match (memory, gpu.mem_used, gpu.mem_total) {
            (Some((used, total)), _, _) => format!("{memory_label} {used:.0}/{total:.0} MiB"),
            (None, Some(used), _) => format!("{memory_label} {used:.0} MiB"),
            (None, None, Some(total)) => format!("{memory_label} —/{total:.0} MiB"),
            _ => format!("{memory_label} —"),
        },
        memory.map(|(used, total)| used / total),
        if memory.is_some_and(|(used, total)| used / total >= 0.95) {
            C_RED
        } else {
            C_HUD
        },
    );

    let temp = gpu
        .temp
        .map_or_else(|| "—".into(), |t| format!("{t:.0} °C"));
    let power = match (gpu.power, gpu.power_limit) {
        (Some(p), Some(limit)) => format!("{p:.1} / {limit:.0} W"),
        (Some(p), None) => format!("{p:.1} W"),
        _ => "—".into(),
    };
    let clocks = match (gpu.sm_clock, gpu.mem_clock) {
        (Some(sm), Some(mem)) => format!("{sm:.0} / {mem:.0} MHz"),
        (Some(sm), None) => format!("{sm:.0} / — MHz"),
        (None, Some(mem)) => format!("— / {mem:.0} MHz"),
        _ => "—".into(),
    };
    let bus = match (gpu.pcie_gen, gpu.pcie_width) {
        (Some(generation), Some(width)) => format!("Gen{generation} ×{width}"),
        _ => gpu.pstate.clone().unwrap_or_else(|| "—".into()),
    };
    let info = vec![
        measure(
            lang.text("Temperature", "温度"),
            temp,
            if gpu.temp.is_some_and(|t| t >= 80.0) {
                C_AMBER
            } else {
                C_HUD
            },
        ),
        measure(lang.text("Board power", "板卡功率"), power, C_MAGENTA),
        measure(
            lang.text("Memory controller", "显存控制器"),
            gpu.mem_util
                .map_or_else(|| "—".into(), |v| format!("{v:.0}%")),
            C_HUD,
        ),
        measure(
            lang.text("Core / VRAM clocks", "核心 / 显存频率"),
            clocks,
            C_HUD,
        ),
        measure(
            lang.text("PCIe / power state", "PCIe / 功耗状态"),
            bus,
            C_HUD,
        ),
    ];
    f.render_widget(Paragraph::new(info), rows[2]);
}

fn draw_hud_center(f: &mut Frame, area: Rect, snap: &Snapshot, spark: &[u64], lang: TuiLanguage) {
    let block = panel(
        format!(" {} ", lang.text("Inference telemetry", "推理遥测")),
        C_HUD,
    );
    let inner = block.inner(area);
    f.render_widget(block, area);
    let runner = active_runner(snap);
    let tps = runner
        .filter(|r| r.processing && r.phase == "decode")
        .map_or_else(|| "—".to_owned(), |r| format!("{:.1} tok/s", r.rate));
    let peak = runner
        .filter(|r| r.peak > 0.0)
        .map_or_else(|| "—".to_owned(), |r| format!("{:.1} tok/s", r.peak));

    let chunks = Layout::vertical([
        Constraint::Length(4),
        Constraint::Length(2),
        Constraint::Length(4),
        Constraint::Min(1),
    ])
    .split(inner);
    let gpu = (snap.gpus.iter().any(|g| g.power.is_some()) || snap.energy.gpu_j > 0.0)
        .then(|| format!("{:.0} J", snap.energy.gpu_j));
    let cpu = snap.energy.cpu_j.map(|j| format!("{j:.0} J"));
    let power = snap
        .gpus
        .iter()
        .filter_map(|g| g.power)
        .chain(snap.win.as_ref().and_then(|s| s.cpu.power))
        .reduce(|sum, watts| sum + watts);
    f.render_widget(
        Paragraph::new(vec![
            measure(lang.text("Live decode", "实时解码速率"), tps, C_HUD),
            measure(lang.text("Observed peak", "观测峰值"), peak, C_CYAN),
            measure(
                lang.text("Measured power", "已测功率"),
                power.map_or_else(|| "—".into(), |watts| format!("{watts:.1} W")),
                C_MAGENTA,
            ),
            measure(
                lang.text("Cumulative energy", "累计能量"),
                format!(
                    "GPU {} · CPU {}",
                    gpu.as_deref().unwrap_or("—"),
                    cpu.as_deref().unwrap_or("—")
                ),
                C_MAGENTA,
            ),
        ]),
        chunks[0],
    );

    let (ctx_label, ctx_ratio) = match runner {
        Some(r) if r.n_ctx.is_some_and(|n| n > 0) => {
            let n_ctx = r.n_ctx.unwrap_or_default();
            let ratio = r.ctx_used as f64 / n_ctx as f64;
            (
                format!(
                    "{} {}/{n_ctx} ({:.0}%)",
                    lang.text("Context", "上下文"),
                    r.ctx_used,
                    ratio * 100.0
                ),
                Some(ratio),
            )
        }
        _ => (format!("{} —", lang.text("Context", "上下文")), None),
    };
    let ctx_col = match ctx_ratio {
        Some(r) if r >= 0.98 => C_RED,
        Some(r) if r >= 0.85 => C_AMBER,
        _ => C_HUD,
    };
    gauge(f, chunks[1], ctx_label, ctx_ratio, ctx_col);

    let visible_samples = spark.len().saturating_sub(inner.width as usize);
    f.render_widget(
        Sparkline::default()
            .block(
                Block::default()
                    .title(Span::styled(
                        lang.text(" Throughput trend ", " 吞吐率趋势 "),
                        Style::default().fg(C_MUTED),
                    ))
                    .borders(Borders::TOP)
                    .border_style(Style::default().fg(C_DIM)),
            )
            .data(&spark[visible_samples..])
            .style(Style::default().fg(C_HUD)),
        chunks[2],
    );

    let mut lines = Vec::new();
    if let Some(load) = runner.and_then(|r| r.load.as_ref()) {
        if let (Some(gpu_layers), Some(total)) = (load.layers_gpu, load.layers_total) {
            lines.push(measure(
                lang.text("GPU offload", "GPU 卸载层数"),
                format!("{gpu_layers}/{total}"),
                if gpu_layers < total { C_AMBER } else { C_HUD },
            ));
        }
        if !load.backends.is_empty() {
            lines.push(measure(
                lang.text("Backend", "计算后端"),
                load.backends.join(" + "),
                C_HUD,
            ));
        }
    }
    if let Some(r) = runner.filter(|r| r.processing) {
        lines.push(measure(
            lang.text("Active request", "当前请求"),
            format!(
                "{} {} · {} {} · {} {}",
                lang.text("in", "输入"),
                r.prompt_tokens,
                lang.text("out", "输出"),
                r.decoded,
                lang.text("cached", "缓存"),
                r.cached
            ),
            C_CYAN,
        ));
    }
    if let Some(r) = runner
        && let Some(t) = if r.processing {
            r.task.as_ref()
        } else {
            r.recent_tasks.first()
        }
    {
        let label = format!("{} #{}", lang.text("Drafts", "草稿"), t.id);
        let (value, color) = draft_label(t.drafts.as_ref(), lang);
        lines.push(measure(&label, value, color));
    }
    f.render_widget(Paragraph::new(lines), chunks[3]);
}

fn draw_sys_panel(f: &mut Frame, area: Rect, snap: &Snapshot, lang: TuiLanguage) {
    let sys = snap.win.as_ref();
    let block = panel(
        format!(
            " {} · {} ",
            lang.text("System", "系统"),
            sys.and_then(|s| s.cpu.name.as_deref())
                .unwrap_or("CPU / RAM"),
        ),
        C_DIM,
    );
    let inner = block.inner(area);
    f.render_widget(block, area);
    let Some(s) = sys else {
        f.render_widget(
            Paragraph::new(lang.text("System telemetry unavailable", "系统遥测不可用"))
                .style(Style::default().fg(C_MUTED))
                .wrap(Wrap { trim: true }),
            inner,
        );
        return;
    };

    let rows = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(2),
        Constraint::Min(1),
    ])
    .split(inner);
    gauge(
        f,
        rows[0],
        format!(
            "CPU {:.1}% ({} {})",
            s.cpu.total,
            s.cpu.logical,
            lang.text("threads", "线程")
        ),
        Some(s.cpu.total / 100.0),
        C_AMBER,
    );

    let used = s.mem.total.saturating_sub(s.mem.avail) as f64;
    let total = s.mem.total as f64;
    let ram = lang.text("RAM", "内存");
    let ratio = (total > 0.0).then_some(used / total);
    gauge(
        f,
        rows[1],
        ratio.map_or_else(
            || format!("{ram} —"),
            |_| format!("{ram} {:.1}/{:.1} GiB", used / GIB, total / GIB),
        ),
        ratio,
        if ratio.is_some_and(|v| v >= 0.9) {
            C_RED
        } else {
            C_HUD
        },
    );

    let mut info = vec![
        measure(
            lang.text("CPU power", "CPU 功率"),
            s.cpu
                .power
                .map_or_else(|| "—".into(), |p| format!("{p:.1} W")),
            C_MAGENTA,
        ),
        measure(
            lang.text("Hard page faults", "硬缺页"),
            s.mem
                .hard_faults
                .map_or_else(|| "—".into(), |h| format!("{h:.0} /s")),
            C_HUD,
        ),
        measure(
            lang.text("Frequency", "频率"),
            s.cpu.mhz.map_or_else(|| "—".into(), |m| format!("{m} MHz")),
            C_HUD,
        ),
    ];
    if let Some(proc) = active_runner(snap).and_then(|r| s.procs.iter().find(|p| p.pid == r.pid)) {
        info.push(measure(
            lang.text("Runner", "推理进程"),
            format!(
                "#{} {:.1}% · {:.2} GiB",
                proc.pid,
                proc.cpu,
                proc.ws as f64 / GIB
            ),
            C_CYAN,
        ));
    }
    f.render_widget(Paragraph::new(info), rows[2]);
}

fn draft_label(stats: Option<&DraftStats>, lang: TuiLanguage) -> (String, Color) {
    let Some(d) = stats else {
        return ("N/A".into(), C_MUTED);
    };
    match d.status.as_str() {
        "measured" => match (d.accepted, d.generated, d.acceptance) {
            (Some(a), Some(g), Some(p)) if g > 0 && a <= g => {
                (format!("{a}/{g} {:.1}%", 100.0 * p), C_HUD)
            }
            (Some(0), Some(0), _) => ("0/0 N/A".into(), C_CYAN),
            _ => ("N/A".into(), C_MUTED),
        },
        "ambiguous" => (lang.text("Ambiguous", "归属不明").into(), C_AMBER),
        "cancelled" => (lang.text("Cancelled", "已取消").into(), C_AMBER),
        "invalid" => (lang.text("Invalid", "无效").into(), C_RED),
        "truncated" => (lang.text("Incomplete", "记录不全").into(), C_AMBER),
        _ => ("N/A".into(), C_MUTED),
    }
}

fn draw_draft_log(f: &mut Frame, area: Rect, snap: &Snapshot, scroll: usize, lang: TuiLanguage) {
    let ambiguous = snap
        .runners
        .iter()
        .any(|r| r.draft_status.as_deref() == Some("ambiguous"));
    let title = if ambiguous {
        lang.text(
            "Draft history · multiple runners, unlabelled events omitted",
            "草稿历史 · 多运行器，已略过归属不明的事件",
        )
    } else {
        lang.text(
            "Draft history · accepted/proposed · HUD observation time",
            "草稿历史 · 采纳数/提出数 · 座舱观测时间",
        )
    };
    let block = panel(
        format!(" {title} "),
        if ambiguous { C_AMBER } else { C_DIM },
    );
    let mut tasks: Vec<&TaskInfo> = snap.runners.iter().flat_map(|r| &r.recent_tasks).collect();
    tasks.sort_by_key(|t| std::cmp::Reverse(t.observed_at));
    if tasks.is_empty() {
        f.render_widget(
            Paragraph::new(lang.text(
                "N/A · No task-scoped log evidence available.",
                "N/A · 暂无可归属到单个任务的日志。",
            ))
            .block(block)
            .style(Style::default().fg(C_MUTED)),
            area,
        );
        return;
    }
    let detailed = area.width >= 98;
    let mut columns = vec![
        (lang.text("Port", "端口"), 6),
        (lang.text("Task", "任务"), 8),
        (lang.text("Slot", "槽位"), 4),
        (lang.text("Accept/Propose", "采纳/提出"), 19),
        (lang.text("Reject", "拒绝"), 6),
    ];
    if detailed {
        columns.extend([
            (lang.text("Output", "输出"), 7),
            ("tok/s", 7),
            (lang.text("Seen", "观测"), 8),
            (lang.text("Source", "来源"), 15),
        ]);
    }
    let header = Row::new(columns.iter().map(|(s, _)| *s))
        .style(Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD));
    let rows = tasks
        .into_iter()
        .skip(scroll)
        .take(area.height.saturating_sub(3) as usize)
        .map(|t| {
            let stats = t.drafts.as_ref();
            let (label, color) = draft_label(stats, lang);
            let mut cells = vec![
                Cell::from(t.port.to_string()),
                Cell::from(t.id.to_string()),
                Cell::from(t.slot_id.map_or_else(|| "—".into(), |v| v.to_string())),
                Cell::from(label).style(Style::default().fg(color)),
                Cell::from(
                    stats
                        .filter(|d| d.status == "measured")
                        .and_then(|d| d.rejected)
                        .map_or_else(|| "—".into(), |n| n.to_string()),
                ),
            ];
            if detailed {
                let source = match stats.map(|d| d.source.as_str()) {
                    Some("task_log") => lang.text("Task log", "任务日志"),
                    Some("statistics_delta") => lang.text("Serial delta", "串行差值"),
                    Some("task_log+statistics_delta") => lang.text("Log + delta", "日志及差值"),
                    _ => "—",
                };
                let time = t
                    .observed_at
                    .and_then(|ts| Local.timestamp_millis_opt(ts).single())
                    .map_or_else(|| "—".into(), |dt| dt.format("%H:%M:%S").to_string());
                let rate = t
                    .tg_tokens
                    .zip(t.tg_ms)
                    .filter(|(_, ms)| *ms > 0.0)
                    .map_or_else(
                        || "—".into(),
                        |(n, ms)| format!("{:.1}", n as f64 * 1000.0 / ms),
                    );
                cells.extend([
                    Cell::from(t.tg_tokens.map_or_else(|| "—".into(), |n| n.to_string())),
                    Cell::from(rate),
                    Cell::from(time),
                    Cell::from(source),
                ]);
            }
            Row::new(cells)
        });
    f.render_widget(
        Table::new(
            rows,
            columns.into_iter().map(|(_, w)| Constraint::Length(w)),
        )
        .header(header)
        .block(block),
        area,
    );
}

fn draw_flight_log(f: &mut Frame, area: Rect, snap: &Snapshot, scroll: usize, lang: TuiLanguage) {
    let block = panel(
        format!(" {} ", lang.text("Inference flight log", "推理飞行日志")),
        C_DIM,
    );
    if snap.sorties.is_empty() {
        f.render_widget(
            Paragraph::new(lang.text("No observed requests yet", "暂无已观测的请求"))
                .style(Style::default().fg(C_MUTED))
                .block(block),
            area,
        );
        return;
    }

    let wide = area.width >= 90;
    let headers = if wide {
        vec![
            lang.text("Time", "时间"),
            lang.text("Source", "来源"),
            lang.text("Input", "输入"),
            lang.text("Output", "输出"),
            "TTFT",
            lang.text("Prefill", "预填充"),
            lang.text("Decode", "解码"),
            lang.text("Total", "总时长"),
            lang.text("Energy", "能量"),
            "tok/J",
            lang.text("Status", "状态"),
        ]
    } else {
        vec![
            lang.text("Time", "时间"),
            lang.text("Output", "输出"),
            "TTFT",
            lang.text("Decode", "解码"),
            lang.text("Status", "状态"),
        ]
    };
    let header = Row::new(headers).style(Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD));
    let rows = snap
        .sorties
        .iter()
        .skip(scroll)
        .take(area.height.saturating_sub(3) as usize)
        .map(|s| {
            let time = Local
                .timestamp_millis_opt(s.start)
                .single()
                .map_or_else(|| "--:--:--".into(), |dt| dt.format("%H:%M:%S").to_string());
            let (status, color) = if s.truncated {
                (lang.text("Truncated", "已截断"), C_RED)
            } else if s.cancelled == Some(true) {
                (lang.text("Cancelled", "已取消"), C_AMBER)
            } else if !s.exact {
                (lang.text("Estimated", "估算"), C_AMBER)
            } else {
                (lang.text("Logged", "日志实测"), C_HUD)
            };

            let output = Cell::from(s.decoded.to_string());
            let ttft = Cell::from(s.ttft.map_or_else(|| "—".into(), |v| format!("{v:.2}s")));
            let decode = Cell::from(s.tg_rate.map_or_else(|| "—".into(), |v| format!("{v:.1}")))
                .style(Style::default().fg(C_HUD).add_modifier(Modifier::BOLD));
            let status = Cell::from(status).style(Style::default().fg(color));
            if wide {
                let source = if s.src == "test" {
                    lang.text("Test", "试跑")
                } else {
                    lang.text("External", "外部")
                };
                let measured_energy = (s.energy_j > 0.0).then_some(s.energy_j);
                Row::new(vec![
                    Cell::from(time),
                    Cell::from(source).style(Style::default().fg(C_CYAN)),
                    Cell::from(s.prompt_tokens.to_string()),
                    output,
                    ttft,
                    Cell::from(s.pp_rate.map_or_else(|| "—".into(), |v| format!("{v:.1}"))),
                    decode,
                    Cell::from(format!(
                        "{:.1}s",
                        s.runner_ms.map_or(s.total, |m| m / 1000.0)
                    )),
                    Cell::from(measured_energy.map_or_else(|| "—".into(), |j| format!("{j:.0}J"))),
                    Cell::from(
                        measured_energy
                            .map_or_else(|| "—".into(), |j| format!("{:.3}", s.decoded as f64 / j)),
                    ),
                    status,
                ])
            } else {
                Row::new(vec![Cell::from(time), output, ttft, decode, status])
            }
        });
    let columns = if wide {
        vec![8, 8, 6, 6, 7, 7, 6, 7, 7, 6, 9]
    } else {
        vec![8, 6, 7, 6, 9]
    };
    f.render_widget(
        Table::new(rows, columns.into_iter().map(Constraint::Length))
            .header(header)
            .block(block),
        area,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_bilingual_draft_history_and_distinguishes_zero_from_all_rejected() {
        let lang = TuiLanguage::En;
        assert_eq!(draft_label(None, lang).0, "N/A");
        assert_eq!(
            draft_label(Some(&DraftStats::from_counts(0, 0, "task_log")), lang).0,
            "0/0 N/A"
        );
        assert_eq!(
            draft_label(Some(&DraftStats::from_counts(5, 0, "task_log")), lang).0,
            "0/5 0.0%"
        );
        assert_eq!(TuiView::FlightLog.next(), TuiView::Drafts);
        assert_eq!(TuiView::Drafts.next(), TuiView::Cockpit);
        let snap = Snapshot {
            runners: vec![RunnerView {
                recent_tasks: vec![TaskInfo {
                    id: 7,
                    port: 6000,
                    slot_id: Some(1),
                    drafts: Some(DraftStats::from_counts(320, 44, "task_log")),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        for (language, title) in [(lang, "Draft history"), (TuiLanguage::Zh, "草稿历史")] {
            for width in [60, 112] {
                let backend = ratatui::backend::TestBackend::new(width, 8);
                let mut term = Terminal::new(backend).unwrap();
                term.draw(|f| draw_draft_log(f, f.area(), &snap, 0, language))
                    .unwrap();
                let text: String = term
                    .backend()
                    .buffer()
                    .content
                    .iter()
                    .map(|c| c.symbol())
                    .collect();
                // A full-width character occupies a glyph and a padding cell.
                assert!(
                    text.replace(' ', "").contains(&title.replace(' ', "")),
                    "{text}"
                );
                assert!(text.contains("44/320"));
                assert!(text.contains("276"));
            }
        }
    }

    #[test]
    fn parses_unicode_sse_data_without_touching_partial_bytes() {
        let mut snap = Snapshot::default();
        snap.models.push(serde_json::json!({"name": "模型"}));
        let payload = format!("data: {}\r", serde_json::to_string(&snap).unwrap());
        let parsed = parse_sse_snapshot(payload.as_bytes()).unwrap();
        assert_eq!(parsed.models[0]["name"], "模型");
        assert!(parse_sse_snapshot(b": heartbeat").is_none());
    }
}
