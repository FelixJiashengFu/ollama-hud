use std::io;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use anyhow::Result;
use chrono::{Local, TimeZone};
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use futures_util::StreamExt;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Gauge, Paragraph, Row, Sparkline, Table, Wrap};
use ratatui::{Frame, Terminal};
use tokio::time::sleep;

use crate::cli::{TuiArgs, default_data_dir, default_log_path, normalize_ollama_host};
use crate::models::Snapshot;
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

pub async fn run_tui(args: TuiArgs) -> Result<()> {
    let latest_remote: Arc<RwLock<Option<Snapshot>>> = Arc::new(RwLock::new(None));
    let mut local_state: Option<Arc<AppState>> = None;

    if let Some(url) = args.url.clone() {
        let target = latest_remote.clone();
        let key = args.key.clone();
        tokio::spawn(async move {
            stream_remote_sse(url, key, target).await;
        });
    } else if let Some(replay_path) = args.replay.clone() {
        let rec = LoadedRecording::from_file(&replay_path)?;
        let st = AppState::new(
            normalize_ollama_host(&args.ollama),
            args.log.unwrap_or_else(default_log_path),
            false,
            String::new(),
            String::new(),
            true,
            FlightStore::in_memory(),
        );
        spawn_replay_driver(st.clone(), rec, args.replay_speed, 200);
        local_state = Some(st);
    } else {
        let data_dir = default_data_dir();
        let store = FlightStore::load(data_dir.join("flights.jsonl"));
        let st = AppState::new(
            normalize_ollama_host(&args.ollama),
            args.log.unwrap_or_else(default_log_path),
            false,
            String::new(),
            String::new(),
            false,
            store,
        );
        spawn_live_collectors(st.clone(), 200);
        local_state = Some(st);
    }

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let res = tui_loop(&mut terminal, local_state, latest_remote, args.fps).await;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    res
}

async fn stream_remote_sse(
    base_url: String,
    key: Option<String>,
    target: Arc<RwLock<Option<Snapshot>>>,
) {
    let base = base_url.trim_end_matches('/');
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());
    let cookie = key.map(|k| format!("cockpit_key={k}"));

    loop {
        let mut req = client.get(format!("{base}/api/stream"));
        if let Some(c) = &cookie {
            req = req.header("cookie", c);
        }
        if let Ok(resp) = req.send().await
            && resp.status().is_success()
        {
            let mut stream = resp.bytes_stream();
            let mut buf = String::new();
            while let Some(Ok(chunk)) = stream.next().await {
                buf.push_str(&String::from_utf8_lossy(&chunk));
                while let Some(pos) = buf.find('\n') {
                    let line = buf[..pos].trim().to_string();
                    buf.drain(..=pos);
                    if let Some(data) = line.strip_prefix("data:")
                        && let Ok(snap) = serde_json::from_str::<Snapshot>(data.trim())
                    {
                        *target.write().expect("remote lock") = Some(snap);
                    }
                }
            }
        }
        sleep(Duration::from_secs(2)).await;
    }
}

async fn tui_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    local_state: Option<Arc<AppState>>,
    remote_snap: Arc<RwLock<Option<Snapshot>>>,
    fps: u64,
) -> Result<()> {
    let tick = Duration::from_millis((1000 / fps.clamp(2, 30)).max(33));
    let mut paused = false;
    let mut frozen_snap: Option<Snapshot> = None;
    let mut tps_spark: Vec<u64> = Vec::with_capacity(120);
    let mut log_scroll: usize = 0;

    loop {
        let snap = if paused {
            frozen_snap.clone().unwrap_or_default()
        } else {
            let s = if let Some(st) = &local_state {
                st.build_snapshot()
            } else {
                remote_snap
                    .read()
                    .expect("remote lock")
                    .clone()
                    .unwrap_or_default()
            };
            let tps_val = s
                .runners
                .iter()
                .find(|r| r.processing)
                .map(|r| (r.rate * 10.0).round() as u64)
                .unwrap_or(0);
            tps_spark.push(tps_val);
            if tps_spark.len() > 120 {
                tps_spark.remove(0);
            }
            frozen_snap = Some(s.clone());
            s
        };

        terminal.draw(|f| draw_ui(f, &snap, &tps_spark, paused, log_scroll))?;

        if event::poll(tick)?
            && let Event::Key(k) = event::read()?
            && k.kind == KeyEventKind::Press
        {
            match k.code {
                KeyCode::Char('q') | KeyCode::Esc => break,
                KeyCode::Char('p') | KeyCode::Char(' ') => paused = !paused,
                KeyCode::Char('r') => {
                    if let Some(st) = &local_state {
                        let now = chrono::Utc::now().timestamp_millis();
                        let mut inner = st.inner.write().expect("state lock");
                        if inner.recorder.is_active() {
                            inner.recorder.stop();
                        } else {
                            inner.recorder.start(now);
                        }
                    }
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    log_scroll = log_scroll.saturating_add(1);
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    log_scroll = log_scroll.saturating_sub(1);
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn draw_ui(f: &mut Frame, snap: &Snapshot, spark: &[u64], paused: bool, log_scroll: usize) {
    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(14),
            Constraint::Length(9),
            Constraint::Length(1),
        ])
        .split(f.area());

    draw_header(f, root[0], snap, paused);

    let deck = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(30),
            Constraint::Percentage(40),
            Constraint::Percentage(30),
        ])
        .split(root[1]);

    draw_gpu_panel(f, deck[0], snap);
    draw_hud_center(f, deck[1], snap, spark);
    draw_sys_panel(f, deck[2], snap);

    draw_flight_log(f, root[2], snap, log_scroll);

    let rec_hint = snap.engine.as_ref().is_some_and(|e| e.recording.active);
    let footer = Paragraph::new(Line::from(vec![
        Span::styled(" [q/Esc] Quit  ", Style::default().fg(C_HUD)),
        Span::styled("[p/Space] Pause  ", Style::default().fg(C_MUTED)),
        Span::styled(
            if rec_hint {
                "[r] ● REC STOP  "
            } else {
                "[r] Record  "
            },
            Style::default().fg(if rec_hint { C_RED } else { C_MUTED }),
        ),
        Span::styled("[↑/↓] Scroll Log  ", Style::default().fg(C_MUTED)),
        Span::styled(
            format!("  Ollama HUD Rust v{}", env!("CARGO_PKG_VERSION")),
            Style::default().fg(C_DIM),
        ),
    ]));
    f.render_widget(footer, root[3]);
}

fn draw_header(f: &mut Frame, area: Rect, snap: &Snapshot, paused: bool) {
    let model = snap
        .models
        .first()
        .and_then(|m| m.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or("— PARKED —");
    let runner = snap
        .runners
        .iter()
        .find(|r| r.processing)
        .or_else(|| snap.runners.first());
    let (phase_txt, phase_col) = if !snap.link.ok {
        ("NOLINK", C_RED)
    } else if let Some(r) = runner {
        if r.processing {
            if r.phase == "decode" {
                ("DECODE", C_HUD)
            } else {
                ("PREFILL", C_CYAN)
            }
        } else if !snap.models.is_empty() {
            ("IDLE", C_DIM)
        } else {
            ("PARKED", C_MUTED)
        }
    } else if !snap.models.is_empty() {
        ("IDLE", C_DIM)
    } else {
        ("PARKED", C_MUTED)
    };

    let gpu_w: f64 = snap.gpus.iter().filter_map(|g| g.power).sum();
    let has_gpu_w = snap.gpus.iter().any(|g| g.power.is_some());
    let cpu_w = snap.win.as_ref().and_then(|w| w.cpu.power);
    let tot_w = if has_gpu_w || cpu_w.is_some() {
        format!("{:.0}W", gpu_w + cpu_w.unwrap_or(0.0))
    } else {
        "— W".to_string()
    };

    let mode_tag = if snap.engine.as_ref().is_some_and(|e| e.replay) {
        " [REPLAY]"
    } else if paused {
        " [PAUSED]"
    } else {
        ""
    };

    let clock = Local::now().format("%H:%M:%S").to_string();
    let line = Line::from(vec![
        Span::styled(
            " ◆ OLLAMA HUD ",
            Style::default().fg(C_HUD).add_modifier(Modifier::BOLD),
        ),
        Span::styled("│ ", Style::default().fg(C_DIM)),
        Span::styled(
            model,
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("  ◆ ", Style::default().fg(phase_col)),
        Span::styled(
            phase_txt,
            Style::default().fg(phase_col).add_modifier(Modifier::BOLD),
        ),
        Span::styled(" ◆  ", Style::default().fg(phase_col)),
        Span::styled(
            format!("PWR {tot_w}"),
            Style::default().fg(C_MAGENTA).add_modifier(Modifier::BOLD),
        ),
        Span::styled(mode_tag, Style::default().fg(C_AMBER)),
        Span::styled(format!("   {clock}"), Style::default().fg(C_HUD)),
    ]);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(C_DIM));
    f.render_widget(Paragraph::new(line).block(block), area);
}

fn draw_gpu_panel(f: &mut Frame, area: Rect, snap: &Snapshot) {
    let g = snap.gpus.first();
    let title = format!(
        " ENGINE · GPU {} ",
        g.and_then(|x| x.name.as_deref()).unwrap_or("")
    );
    let block = Block::default()
        .title(Span::styled(
            title,
            Style::default().fg(C_HUD).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(C_DIM));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let Some(gpu) = g else {
        let msg = snap
            .gpu_err
            .as_deref()
            .unwrap_or("Waiting for GPU telemetry...");
        f.render_widget(
            Paragraph::new(msg)
                .style(Style::default().fg(C_MUTED))
                .wrap(Wrap { trim: true }),
            inner,
        );
        return;
    };

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Length(2),
            Constraint::Min(4),
        ])
        .split(inner);

    let util = gpu.util.unwrap_or(0.0).clamp(0.0, 100.0);
    let g_util = Gauge::default()
        .gauge_style(Style::default().fg(C_CYAN).bg(Color::Rgb(8, 24, 20)))
        .ratio(util / 100.0)
        .label(format!("Compute {util:>3.0}%"));
    f.render_widget(g_util, rows[0]);

    let (v_used, v_tot) = (
        gpu.mem_used.unwrap_or(0.0),
        gpu.mem_total.unwrap_or(1.0).max(1.0),
    );
    let v_ratio = (v_used / v_tot).clamp(0.0, 1.0);
    let v_col = if v_ratio >= 0.95 { C_RED } else { C_HUD };
    let g_vram = Gauge::default()
        .gauge_style(Style::default().fg(v_col).bg(Color::Rgb(8, 24, 20)))
        .ratio(v_ratio)
        .label(format!("VRAM {v_used:.0}/{v_tot:.0} MiB"));
    f.render_widget(g_vram, rows[1]);

    let temp_str = gpu
        .temp
        .map(|t| format!("{t:.0}°C"))
        .unwrap_or_else(|| "—".into());
    let pwr_str = match (gpu.power, gpu.power_limit) {
        (Some(p), Some(lim)) => format!("{p:.1} / {lim:.0} W"),
        (Some(p), None) => format!("{p:.1} W"),
        _ => "—".into(),
    };
    let clk_str = match (gpu.sm_clock, gpu.mem_clock) {
        (Some(sm), Some(mc)) => format!("SM {sm:.0} · Mem {mc:.0} MHz"),
        _ => "—".into(),
    };
    let pcie_str = match (gpu.pcie_gen, gpu.pcie_width) {
        (Some(pcie_gen), Some(w)) => format!("Gen{pcie_gen} ×{w}"),
        _ => gpu.pstate.clone().unwrap_or_else(|| "—".into()),
    };
    let info = vec![
        Line::from(vec![
            Span::styled("Temp    : ", Style::default().fg(C_MUTED)),
            Span::styled(
                temp_str,
                Style::default().fg(if gpu.temp.unwrap_or(0.0) >= 80.0 {
                    C_AMBER
                } else {
                    C_HUD
                }),
            ),
        ]),
        Line::from(vec![
            Span::styled("Power   : ", Style::default().fg(C_MUTED)),
            Span::styled(pwr_str, Style::default().fg(C_MAGENTA)),
        ]),
        Line::from(vec![
            Span::styled("MemCtrl : ", Style::default().fg(C_MUTED)),
            Span::styled(
                gpu.mem_util
                    .map(|v| format!("{v:.0}%"))
                    .unwrap_or_else(|| "—".into()),
                Style::default().fg(C_HUD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Clocks  : ", Style::default().fg(C_MUTED)),
            Span::raw(clk_str),
        ]),
        Line::from(vec![
            Span::styled("Bus/PSt : ", Style::default().fg(C_MUTED)),
            Span::raw(pcie_str),
        ]),
    ];
    f.render_widget(Paragraph::new(info), rows[2]);
}

fn draw_hud_center(f: &mut Frame, area: Rect, snap: &Snapshot, spark: &[u64]) {
    let block = Block::default()
        .title(Span::styled(
            " PRIMARY FLIGHT DISPLAY ",
            Style::default().fg(C_HUD).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(C_HUD));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let runner = snap
        .runners
        .iter()
        .find(|r| r.processing)
        .or_else(|| snap.runners.first());

    let tps = runner
        .filter(|r| r.processing)
        .map(|r| r.rate)
        .unwrap_or(0.0);
    let peak = runner.map(|r| r.peak).unwrap_or(0.0);
    let n_ctx = runner.and_then(|r| r.n_ctx).unwrap_or(4096).max(1);
    let ctx_used = runner.map(|r| r.ctx_used).unwrap_or(0);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(4),
            Constraint::Length(2),
            Constraint::Min(3),
        ])
        .split(inner);

    let readout = Paragraph::new(vec![
        Line::from(vec![
            Span::styled(" DECODE ", Style::default().fg(C_MUTED)),
            Span::styled(
                format!("{tps:>6.1} tok/s"),
                Style::default().fg(C_HUD).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("   PEAK {peak:.1}"), Style::default().fg(C_CYAN)),
        ]),
        Line::from(vec![
            Span::styled(" ENERGY ", Style::default().fg(C_MUTED)),
            Span::styled(
                format!(
                    "GPU {:.0} J  ·  CPU {}",
                    snap.energy.gpu_j,
                    snap.energy
                        .cpu_j
                        .map(|j| format!("{j:.0} J"))
                        .unwrap_or_else(|| "—".into())
                ),
                Style::default().fg(C_MAGENTA),
            ),
        ]),
    ]);
    f.render_widget(readout, chunks[0]);

    let sp = Sparkline::default()
        .block(
            Block::default()
                .title(Span::styled(" Speed Tape ", Style::default().fg(C_MUTED)))
                .borders(Borders::TOP)
                .border_style(Style::default().fg(C_DIM)),
        )
        .data(spark)
        .style(Style::default().fg(C_HUD));
    f.render_widget(sp, chunks[1]);

    let ctx_ratio = (ctx_used as f64 / n_ctx as f64).clamp(0.0, 1.0);
    let ctx_col = if ctx_ratio >= 0.98 {
        C_RED
    } else if ctx_ratio >= 0.85 {
        C_AMBER
    } else {
        C_HUD
    };
    let ctx_gauge = Gauge::default()
        .gauge_style(Style::default().fg(ctx_col).bg(Color::Rgb(8, 24, 20)))
        .ratio(ctx_ratio)
        .label(format!(
            "CTX {ctx_used}/{n_ctx} ({:.0}%)",
            ctx_ratio * 100.0
        ));
    f.render_widget(ctx_gauge, chunks[2]);

    // Layer offload & active request details
    let mut lines = Vec::new();
    if let Some(load) = runner.and_then(|r| r.load.as_ref())
        && let (Some(lg), Some(lt)) = (load.layers_gpu, load.layers_total)
        && lt > 0
    {
        let lc = lt.saturating_sub(lg);
        let width = inner.width.saturating_sub(20).clamp(10, 40) as usize;
        let cpu_cells = ((lc as f64 / lt as f64) * width as f64).round() as usize;
        let gpu_cells = width.saturating_sub(cpu_cells);
        lines.push(Line::from(vec![
            Span::styled("Layers : ", Style::default().fg(C_MUTED)),
            Span::styled("█".repeat(cpu_cells), Style::default().fg(C_AMBER)),
            Span::styled("█".repeat(gpu_cells), Style::default().fg(C_HUD)),
            Span::styled(
                format!(" GPU {lg}/{lt}"),
                Style::default().fg(if lc > 0 { C_AMBER } else { C_HUD }),
            ),
        ]));
        if !load.backends.is_empty() {
            lines.push(Line::from(vec![
                Span::styled("Backend: ", Style::default().fg(C_MUTED)),
                Span::raw(load.backends.join(" + ")),
            ]));
        }
    }
    if let Some(r) = runner
        && r.processing
    {
        lines.push(Line::from(vec![
            Span::styled("Live   : ", Style::default().fg(C_CYAN)),
            Span::raw(format!(
                "in {} tok · out {} tok · cached {}",
                r.prompt_tokens, r.decoded, r.cached
            )),
        ]));
    }
    f.render_widget(Paragraph::new(lines), chunks[3]);
}

fn draw_sys_panel(f: &mut Frame, area: Rect, snap: &Snapshot) {
    let sys = snap.win.as_ref();
    let title = format!(
        " SYSTEM · CPU/RAM {} ",
        sys.and_then(|s| s.cpu.name.as_deref())
            .map(|n| n.chars().take(18).collect::<String>())
            .unwrap_or_default()
    );
    let block = Block::default()
        .title(Span::styled(
            title,
            Style::default().fg(C_HUD).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(C_DIM));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let Some(s) = sys else {
        f.render_widget(
            Paragraph::new("Initializing system telemetry...").style(Style::default().fg(C_MUTED)),
            inner,
        );
        return;
    };

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Length(2),
            Constraint::Min(4),
        ])
        .split(inner);

    let cpu_ratio = (s.cpu.total / 100.0).clamp(0.0, 1.0);
    let g_cpu = Gauge::default()
        .gauge_style(Style::default().fg(C_AMBER).bg(Color::Rgb(8, 24, 20)))
        .ratio(cpu_ratio)
        .label(format!("CPU {:>4.1}% ({}T)", s.cpu.total, s.cpu.logical));
    f.render_widget(g_cpu, rows[0]);

    let ram_used = s.mem.total.saturating_sub(s.mem.avail) as f64;
    let ram_tot = (s.mem.total as f64).max(1.0);
    let ram_ratio = (ram_used / ram_tot).clamp(0.0, 1.0);
    let gib = 1024.0 * 1024.0 * 1024.0;
    let g_ram = Gauge::default()
        .gauge_style(
            Style::default()
                .fg(if ram_ratio >= 0.90 { C_RED } else { C_HUD })
                .bg(Color::Rgb(8, 24, 20)),
        )
        .ratio(ram_ratio)
        .label(format!(
            "RAM {:.1}/{:.1} GiB",
            ram_used / gib,
            ram_tot / gib
        ));
    f.render_widget(g_ram, rows[1]);

    let rproc = s.procs.iter().find(|p| p.role == "runner");
    let mut info = vec![
        Line::from(vec![
            Span::styled("CPU Pwr : ", Style::default().fg(C_MUTED)),
            Span::styled(
                s.cpu
                    .power
                    .map(|p| format!("{p:.1} W (RAPL)"))
                    .unwrap_or_else(|| "—".into()),
                Style::default().fg(C_MAGENTA),
            ),
        ]),
        Line::from(vec![
            Span::styled("Faults  : ", Style::default().fg(C_MUTED)),
            Span::raw(
                s.mem
                    .hard_faults
                    .map(|h| format!("{h:.0} pg/s"))
                    .unwrap_or_else(|| "—".into()),
            ),
        ]),
        Line::from(vec![
            Span::styled("Freq    : ", Style::default().fg(C_MUTED)),
            Span::raw(
                s.cpu
                    .mhz
                    .map(|m| format!("{m} MHz"))
                    .unwrap_or_else(|| "—".into()),
            ),
        ]),
    ];
    if let Some(rp) = rproc {
        info.push(Line::from(vec![
            Span::styled("Runner  : ", Style::default().fg(C_CYAN)),
            Span::raw(format!(
                "#{} {:.1}% · {:.2} GiB",
                rp.pid,
                rp.cpu,
                rp.ws as f64 / gib
            )),
        ]));
    }
    f.render_widget(Paragraph::new(info), rows[2]);
}

fn draw_flight_log(f: &mut Frame, area: Rect, snap: &Snapshot, scroll: usize) {
    let header = Row::new([
        "Time", "Src", "In", "Out", "TTFT", "Prefill", "Decode", "Total", "Energy", "tok/J",
        "Status",
    ])
    .style(Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD));

    let rows: Vec<Row> = snap
        .sorties
        .iter()
        .skip(scroll)
        .take(20)
        .map(|s| {
            let tm = Local
                .timestamp_millis_opt(s.start)
                .single()
                .map(|dt| dt.format("%H:%M:%S").to_string())
                .unwrap_or_else(|| "--:--:--".into());
            let eff = if s.energy_j > 0.0 && s.decoded > 0 {
                format!("{:.3}", s.decoded as f64 / s.energy_j)
            } else {
                "—".into()
            };
            let (st_txt, st_col) = if s.truncated {
                ("TRUNC", C_RED)
            } else if s.cancelled == Some(true) {
                ("ABORT", C_AMBER)
            } else if !s.exact {
                ("EST", C_AMBER)
            } else {
                ("OK", C_HUD)
            };
            Row::new(vec![
                Cell::from(tm),
                Cell::from(if s.src == "test" { "TEST" } else { "EXT" })
                    .style(Style::default().fg(C_CYAN)),
                Cell::from(s.prompt_tokens.to_string()),
                Cell::from(s.decoded.to_string()),
                Cell::from(
                    s.ttft
                        .map(|v| format!("{v:.2}s"))
                        .unwrap_or_else(|| "—".into()),
                ),
                Cell::from(
                    s.pp_rate
                        .map(|v| format!("{v:.1}"))
                        .unwrap_or_else(|| "—".into()),
                ),
                Cell::from(
                    s.tg_rate
                        .map(|v| format!("{v:.1}"))
                        .unwrap_or_else(|| "—".into()),
                )
                .style(Style::default().fg(C_HUD).add_modifier(Modifier::BOLD)),
                Cell::from(format!(
                    "{:.1}s",
                    s.runner_ms.map(|m| m / 1000.0).unwrap_or(s.total)
                )),
                Cell::from(format!("{:.0}J", s.energy_j)),
                Cell::from(eff),
                Cell::from(st_txt).style(Style::default().fg(st_col)),
            ])
        })
        .collect();

    let widths = [
        Constraint::Length(9),
        Constraint::Length(5),
        Constraint::Length(7),
        Constraint::Length(7),
        Constraint::Length(7),
        Constraint::Length(8),
        Constraint::Length(8),
        Constraint::Length(7),
        Constraint::Length(8),
        Constraint::Length(7),
        Constraint::Length(6),
    ];

    let table = Table::new(rows, widths).header(header).block(
        Block::default()
            .title(Span::styled(
                " FLIGHT LOG (Sorties) ",
                Style::default().fg(C_HUD).add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(C_DIM)),
    );
    f.render_widget(table, area);
}
