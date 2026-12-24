//! Settings → Performance → Process Viewer: what RustCord is using right
//! now. Its own process and the helpers it started (the embedded browser
//! behind the login page and embed players), with memory, processor use and
//! threads for each, the last minute as graphs, and a button that hands
//! unused memory back to the system.
//!
//! Nothing is sampled unless the page is open; then once a second.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use crate::app::RustCord;
use crate::diagnostics::ProcessInfo;
use crate::style::{bold_font, medium, overlay, Theme};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, RichText, Sense, Shape, Stroke, Ui};

/// How much history the graphs show: a sample a second.
const HISTORY: usize = 60;
const SAMPLE_EVERY: Duration = Duration::from_secs(1);

/// The system's name and its own process monitor, for the explanations.
const SYSTEM: &str = if cfg!(windows) {
    "Windows"
} else if cfg!(target_os = "macos") {
    "macOS"
} else {
    "the system"
};
const MONITOR: &str = if cfg!(windows) {
    "Task Manager"
} else if cfg!(target_os = "macos") {
    "Activity Monitor"
} else {
    "your system monitor"
};

#[derive(Default)]
pub struct ProcessViewer {
    /// RustCord first, then its helpers.
    processes: Vec<ProcessInfo>,
    /// Each process's share of the whole processor since the last sample, 0–100.
    cpu: HashMap<u32, f32>,
    sampled: Option<Instant>,
    /// Processor seconds per process at the last sample.
    cpu_before: HashMap<u32, f64>,
    /// Totals over the last minute: memory in MB, processor in percent.
    memory_history: VecDeque<f32>,
    cpu_history: VecDeque<f32>,
    /// What "Free unused memory" last gave back, and when.
    freed: Option<(i64, Instant)>,
}

/// A process's memory as Task Manager counts it (private pages in RAM), or
/// all of its pages in RAM where Windows wouldn't tell them apart.
fn memory(p: &ProcessInfo) -> u64 {
    p.private_working_set.unwrap_or(p.working_set)
}

fn mb(bytes: u64) -> String {
    let v = bytes as f64 / (1024.0 * 1024.0);
    if v >= 100.0 {
        format!("{v:.0} MB")
    } else {
        format!("{v:.1} MB")
    }
}

fn percent(v: f32) -> String {
    if v < 0.05 {
        "0%".into()
    } else if v < 10.0 {
        format!("{v:.1}%")
    } else {
        format!("{v:.0}%")
    }
}

/// What RustCord's embedded browsers are showing right now: the embed
/// player (its own profile folder) and the page one (login or captcha).
struct WebPurposes {
    player: Option<String>,
    page: Option<String>,
}

impl WebPurposes {
    /// The only one open, for helpers that don't say which they serve.
    fn only(&self) -> Option<&String> {
        match (&self.player, &self.page) {
            (Some(p), None) | (None, Some(p)) => Some(p),
            _ => None,
        }
    }
}

/// A WebView2 process's job, from its command line: no `--type` is the one
/// that runs the others.
fn webview2_role(cmd: &str) -> &'static str {
    let arg = |name: &str| cmd.split_whitespace().find_map(|a| a.strip_prefix(name)).map(|v| v.trim_matches('"'));
    match arg("--type=") {
        None => "main",
        Some("renderer") => "page",
        Some("gpu-process") => "graphics",
        Some("crashpad-handler") => "crash reporter",
        Some("utility") => match arg("--utility-sub-type=").unwrap_or("") {
            s if s.starts_with("network.") => "network",
            s if s.starts_with("storage.") => "storage",
            s if s.starts_with("audio.") => "audio",
            s if s.starts_with("video_capture.") => "camera",
            _ => "helper",
        },
        Some(_) => "helper",
    }
}

/// A WebKitGTK process's job, from its name (Linux trims names to 15 chars).
fn webkit_role(name: &str) -> Option<&'static str> {
    let n = name.strip_prefix("WebKit")?;
    Some(if n.starts_with("WebProc") {
        "page"
    } else if n.starts_with("NetworkPr") {
        "network"
    } else if n.starts_with("GPUProc") {
        "graphics"
    } else {
        "helper"
    })
}

/// What a process is: QuizCord, or a helper named for what it serves (a
/// YouTube player, the login page) and its job there (page, network…).
fn describe(p: &ProcessInfo, main: bool, all: &[ProcessInfo], web: &WebPurposes) -> String {
    if main {
        return "RustCord".into();
    }
    // Whose profile a WebView2 process serves: its own command line says, or
    // the one of the WebView2 process that started it.
    let profile = |p: &ProcessInfo| p.command_line.as_deref().filter(|c| c.contains("--user-data-dir")).map(|c| c.contains("embed-player"));
    let purpose = |player: Option<bool>| {
        match player {
            Some(true) => web.player.clone(),
            Some(false) => web.page.clone(),
            None => web.only().cloned(),
        }
        .unwrap_or_else(|| crate::i18n::tr("Embedded browser").into())
    };
    if p.name.eq_ignore_ascii_case("msedgewebview2.exe") {
        let player = profile(p).or_else(|| all.iter().find(|q| q.pid == p.parent).and_then(profile));
        let purpose = purpose(player);
        return match p.command_line.as_deref().map(webview2_role) {
            Some("main") => format!("{purpose} (WebView2)"),
            Some(role) => format!("{purpose}: {}", crate::i18n::tr(role)),
            None => format!("{purpose} (WebView2)"),
        };
    }
    if let Some(role) = webkit_role(&p.name) {
        return format!("{}: {}", purpose(None), crate::i18n::tr(role));
    }
    match p.name.to_ascii_lowercase().as_str() {
        "rustcord.exe" => crate::i18n::tr("RustCord helper").into(),
        _ => p.name.clone(),
    }
}

impl ProcessViewer {
    fn sample(&mut self) {
        let now = Instant::now();
        let elapsed = self.sampled.map(|t| now.duration_since(t).as_secs_f64());
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
        let processes = crate::diagnostics::process_tree();
        let mut cpu = HashMap::new();
        if let Some(dt) = elapsed.filter(|dt| *dt > 0.05) {
            for p in &processes {
                if let Some(before) = self.cpu_before.get(&p.pid) {
                    cpu.insert(p.pid, ((p.cpu_seconds - before).max(0.0) / dt / cores * 100.0) as f32);
                }
            }
        }
        self.cpu_before = processes.iter().map(|p| (p.pid, p.cpu_seconds)).collect();
        self.cpu = cpu;
        self.sampled = Some(now);
        for (history, value) in [
            (&mut self.memory_history, processes.iter().map(memory).sum::<u64>() as f32 / (1024.0 * 1024.0)),
            (&mut self.cpu_history, self.cpu.values().sum::<f32>()),
        ] {
            history.push_back(value);
            while history.len() > HISTORY {
                history.pop_front();
            }
        }
        self.processes = processes;
    }
}

/// A figure with its label under it, in a tile.
fn tile(ui: &mut Ui, t: &Theme, rect: Rect, value: &str, label: &str, hint: &str) {
    ui.painter().rect(rect, 8.0, overlay(0.06), Stroke::new(1.0_f32, t.border_subtle));
    ui.painter().text(pos2(rect.left() + 14.0, rect.top() + 26.0), Align2::LEFT_CENTER, value, bold_font(22.0), t.header_primary);
    ui.painter().text(pos2(rect.left() + 14.0, rect.top() + 52.0), Align2::LEFT_CENTER, crate::i18n::tr(label), medium(13.0), t.text_muted);
    ui.interact(rect, ui.id().with(("pv_tile", label)), Sense::hover()).on_hover_text(crate::i18n::tr(hint));
}

/// The last minute of `values` as a filled line, newest on the right, the
/// scale's top (`ceiling`) labelled.
fn graph(ui: &mut Ui, t: &Theme, rect: Rect, title: &str, values: &VecDeque<f32>, ceiling: f32, top_label: &str, color: Color32) {
    ui.painter().rect(rect, 8.0, overlay(0.06), Stroke::new(1.0_f32, t.border_subtle));
    ui.painter().text(pos2(rect.left() + 12.0, rect.top() + 16.0), Align2::LEFT_CENTER, crate::i18n::tr(title), medium(13.0), t.text_muted);
    ui.painter().text(pos2(rect.right() - 12.0, rect.top() + 16.0), Align2::RIGHT_CENTER, top_label, FontId::proportional(12.0), t.text_muted);
    let plot = Rect::from_min_max(pos2(rect.left() + 12.0, rect.top() + 30.0), pos2(rect.right() - 12.0, rect.bottom() - 10.0));
    ui.painter().hline(plot.x_range(), plot.bottom(), Stroke::new(1.0_f32, t.border_subtle));
    if values.len() < 2 {
        return;
    }
    let step = plot.width() / (HISTORY - 1) as f32;
    let first = plot.right() - step * (values.len() - 1) as f32;
    let points: Vec<egui::Pos2> = values
        .iter()
        .enumerate()
        .map(|(i, v)| pos2(first + step * i as f32, plot.bottom() - (v / ceiling.max(0.001)).clamp(0.0, 1.0) * plot.height()))
        .collect();
    // The area under the line, a strip at a time (each strip is convex).
    let fill = color.gamma_multiply(0.18);
    for pair in points.windows(2) {
        ui.painter().add(Shape::convex_polygon(vec![pair[0], pair[1], pos2(pair[1].x, plot.bottom()), pos2(pair[0].x, plot.bottom())], fill, Stroke::NONE));
    }
    ui.painter().add(Shape::line(points, Stroke::new(1.5_f32, color)));
}

/// A round figure a little above `peak`, so the line doesn't hug the top.
fn ceiling_for(peak: f32, steps: &[f32]) -> f32 {
    steps.iter().copied().find(|s| *s >= peak * 1.15).unwrap_or_else(|| (peak * 1.25 / 100.0).ceil() * 100.0)
}

impl RustCord {
    /// What the embedded browsers are for right now, for the process list.
    fn web_purposes(&self) -> WebPurposes {
        let player = self.embed_view.as_ref().map(|v| match v.playing {
            Some(((msg, index), ch)) => {
                let provider = self
                    .store
                    .messages
                    .get(&ch)
                    .and_then(|cm| cm.list.iter().find(|m| m.id == msg))
                    .and_then(|m| m.embeds.get(index))
                    .and_then(|e| e.provider.as_ref())
                    .map(|p| p.name.clone())
                    .filter(|n| !n.trim().is_empty());
                match provider {
                    Some(name) => crate::i18n::trf("{provider} player", &[("provider", &name)]),
                    None => crate::i18n::tr("Video player").into(),
                }
            }
            None => crate::i18n::tr("Video player (ready)").into(),
        });
        let page = if self.login_view.is_some() {
            Some(crate::i18n::tr("Login page").into())
        } else if self.captcha.as_ref().is_some_and(|c| c.view.is_some()) {
            Some(crate::i18n::tr("Captcha").into())
        } else {
            None
        };
        WebPurposes { player, page }
    }

    pub(super) fn process_viewer_tab(&mut self, ui: &mut Ui, t: &Theme) {
        // A fresh sample every second while the page is open.
        if self.process_viewer.sampled.is_none_or(|at| at.elapsed() >= SAMPLE_EVERY) {
            self.process_viewer.sample();
        }
        ui.ctx().request_repaint_after(SAMPLE_EVERY);
        let web = self.web_purposes();
        let pv = &self.process_viewer;

        ui.label(RichText::new(crate::i18n::tr("Process Viewer")).font(bold_font(20.0)).color(t.header_primary));
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(crate::i18n::tr("What RustCord is using right now: its own process and any helpers it has started. Updated every second while this page is open.")).size(14.0).color(t.text_muted)).wrap());
        ui.add_space(16.0);

        let total_memory: u64 = pv.processes.iter().map(memory).sum();
        let total_in_ram: u64 = pv.processes.iter().map(|p| p.working_set).sum();
        let total_cpu: f32 = pv.cpu.values().sum();
        let threads: u32 = pv.processes.iter().map(|p| p.threads).sum();

        // ---- the four figures ----
        let width = ui.available_width();
        let gap = 12.0;
        let (row, _) = ui.allocate_exact_size(vec2(width, 72.0), Sense::hover());
        let w = (width - gap * 3.0) / 4.0;
        let tiles = [
            (mb(total_memory), "Memory", crate::i18n::trf("RAM only RustCord is using. This is the figure {monitor} shows.", &[("monitor", &crate::i18n::tr(MONITOR))])),
            (mb(total_in_ram), "In RAM, with shared", crate::i18n::trf("Everything of RustCord's that is in RAM, including program files and fonts that {system} shares with other apps.", &[("system", &crate::i18n::tr(SYSTEM))])),
            (percent(total_cpu), "Processor", "Share of the whole processor used over the last second.".to_string()),
            (threads.to_string(), "Threads", "Threads across RustCord and its helpers.".to_string()),
        ];
        for (i, (value, label, hint)) in tiles.iter().enumerate() {
            let r = Rect::from_min_size(pos2(row.left() + (w + gap) * i as f32, row.top()), vec2(w, 72.0));
            tile(ui, t, r, value, label, hint);
        }
        ui.add_space(12.0);

        // ---- the last minute ----
        let (row, _) = ui.allocate_exact_size(vec2(width, 120.0), Sense::hover());
        let w = (width - gap) / 2.0;
        let peak_memory = pv.memory_history.iter().copied().fold(0.0f32, f32::max);
        let memory_top = ceiling_for(peak_memory, &[50.0, 100.0, 150.0, 200.0, 300.0, 400.0, 600.0, 800.0, 1200.0, 1600.0]);
        let peak_cpu = pv.cpu_history.iter().copied().fold(0.0f32, f32::max);
        let cpu_top = ceiling_for(peak_cpu, &[5.0, 10.0, 25.0, 50.0, 100.0]);
        graph(ui, t, Rect::from_min_size(row.min, vec2(w, 120.0)), "Memory, last minute", &pv.memory_history, memory_top, &format!("{memory_top:.0} MB"), t.accent);
        graph(ui, t, Rect::from_min_size(pos2(row.left() + w + gap, row.top()), vec2(w, 120.0)), "Processor, last minute", &pv.cpu_history, cpu_top, &format!("{cpu_top:.0}%"), Color32::from_rgb(0x23, 0xa5, 0x5a));
        ui.add_space(20.0);

        // ---- the processes ----
        ui.label(RichText::new(crate::i18n::tr("Processes")).font(bold_font(16.0)).color(t.header_primary));
        ui.add_space(8.0);
        // Columns: name (the rest), then right-aligned figures.
        let columns = [("PID", 70.0), ("Processor", 86.0), ("Memory", 92.0), ("Threads", 72.0)];
        let figures: f32 = columns.iter().map(|c| c.1).sum();
        let (head, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
        ui.painter().text(pos2(head.left() + 12.0, head.center().y), Align2::LEFT_CENTER, crate::i18n::tr("Name"), bold_font(12.0), t.text_muted);
        let mut x = head.right() - 12.0 - figures;
        for (label, w) in columns {
            x += w;
            ui.painter().text(pos2(x, head.center().y), Align2::RIGHT_CENTER, crate::i18n::tr(label), bold_font(12.0), t.text_muted);
        }
        ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0_f32, t.border_subtle));
        for (i, p) in pv.processes.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(vec2(width, 40.0), Sense::hover());
            if resp.hovered() {
                ui.painter().rect_filled(r, 6.0, overlay(0.06));
            }
            // Helpers sit a step in under QuizCord.
            let indent = if i == 0 { 0.0 } else { 18.0 };
            let name = describe(p, i == 0, &pv.processes, &web);
            let clip = ui.painter_at(Rect::from_min_max(r.min, pos2(r.right() - 12.0 - figures - 8.0, r.bottom())));
            clip.text(pos2(r.left() + 12.0 + indent, r.center().y), Align2::LEFT_CENTER, &name, medium(15.0), if i == 0 { t.header_primary } else { t.text_normal });
            let cells = [p.pid.to_string(), pv.cpu.get(&p.pid).map_or_else(|| "–".to_string(), |c| percent(*c)), mb(memory(p)), p.threads.to_string()];
            let mut x = r.right() - 12.0 - figures;
            for ((_, w), text) in columns.iter().zip(cells) {
                x += w;
                ui.painter().text(pos2(x, r.center().y), Align2::RIGHT_CENTER, text, FontId::proportional(14.0), t.text_normal);
            }
            resp.on_hover_text(crate::i18n::trf("{name}\nIn RAM with shared: {shared}\nReserved (commit): {commit}\nHandles: {handles}", &[("name", &p.name), ("shared", &mb(p.working_set)), ("commit", &mb(p.committed)), ("handles", &p.handles)]));
            ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0_f32, t.border_subtle));
        }
        if pv.processes.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new(crate::i18n::tr("Process details aren't available on this system.")).size(14.0).color(t.text_muted));
        }
        ui.add_space(20.0);

        // ---- QuizCord itself, in more detail ----
        if let Some(me) = pv.processes.first() {
            ui.label(RichText::new(crate::i18n::tr("RustCord in detail")).font(bold_font(16.0)).color(t.header_primary));
            ui.add_space(8.0);
            let up = ui.input(|i| i.time) as u64;
            let uptime = if up >= 3600 {
                crate::i18n::trf("{h} h {m} min", &[("h", &(up / 3600)), ("m", &(up % 3600 / 60))])
            } else if up >= 60 {
                crate::i18n::trf("{m} min {s} s", &[("m", &(up / 60)), ("s", &(up % 60))])
            } else {
                crate::i18n::trf("{s} s", &[("s", &up)])
            };
            let rows = [
                ("Reserved memory (commit)", mb(me.committed), crate::i18n::trf("Memory {system} has set aside for RustCord, whether it is in RAM or not.", &[("system", &crate::i18n::tr(SYSTEM))])),
                ("Most in RAM since it started", mb(me.peak_working_set), "The highest the \"In RAM, with shared\" figure has been.".to_string()),
                ("Processor time used", format!("{:.1} s", me.cpu_seconds), "Total processor time since QuizCord started.".to_string()),
                ("Handles", me.handles.to_string(), "Open files, connections and other system objects.".to_string()),
                ("Running for", uptime, String::new()),
            ];
            for (label, value, hint) in rows {
                let (r, resp) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
                ui.painter().text(pos2(r.left() + 12.0, r.center().y), Align2::LEFT_CENTER, crate::i18n::tr(label), FontId::proportional(14.0), t.text_normal);
                ui.painter().text(pos2(r.right() - 12.0, r.center().y), Align2::RIGHT_CENTER, value, medium(14.0), t.header_primary);
                ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0_f32, t.border_subtle));
                if !hint.is_empty() {
                    resp.on_hover_text(crate::i18n::tr(&hint));
                }
            }
            ui.add_space(20.0);
        }

        // ---- hand memory back ----
        let mut free = false;
        ui.horizontal(|ui| {
            free = super::button::Button::secondary("Free unused memory").size(super::button::Size::Sm).show(ui, t).clicked();
            ui.add_space(8.0);
            if let Some((freed, _)) = pv.freed.filter(|(_, at)| at.elapsed() < Duration::from_secs(8)) {
                let text = if freed > 0 { crate::i18n::trf("Handed {freed} MB back to {system}.", &[("freed", &freed), ("system", &crate::i18n::tr(SYSTEM))]) } else { crate::i18n::tr("Nothing more to hand back.").to_string() };
                ui.label(RichText::new(text).size(14.0).color(t.text_muted));
            }
        });
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(crate::i18n::trf("Hands memory QuizCord isn't using back to {system}. QuizCord also does this by itself when it has been quiet for a while.", &[("system", &crate::i18n::tr(SYSTEM))])).size(13.0).color(t.text_muted)).wrap());
        if free {
            let before = crate::diagnostics::working_set_mb() as i64;
            crate::diagnostics::release_unused_memory();
            crate::diagnostics::trim_working_set();
            let after = crate::diagnostics::working_set_mb() as i64;
            self.process_viewer.freed = Some((before - after, Instant::now()));
            self.process_viewer.sample();
        }
    }
}
