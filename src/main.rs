#![cfg_attr(windows, windows_subsystem = "windows")]
//! DevTextTools — GUI shell + CLI. All real work lives in the library's
//! operation registry, dispatched identically here, so there are no
//! GUI-only features.

use devtexttools::ops::{run_pipeline, sensitive_tool_id};
use devtexttools::project_replace::{preview, replace_text, RepHits};
use devtexttools::{all_ops, fmt_clock, paths, run_op, Op};
use std::io::Read;
#[cfg(windows)]
use std::sync::OnceLock;
use std::time::{Duration, Instant};

mod ui_layout;
#[cfg(all(windows, feature = "stack-floor-diagnostic"))]
mod stack_floor;
#[cfg(all(not(windows), feature = "stack-floor-diagnostic"))]
compile_error!("The stack-floor diagnostic is Windows only.");

type ToolCategory = (&'static str, Vec<(usize, &'static str)>);

const GREEN: egui::Color32 = egui::Color32::from_rgb(98, 231, 156);
const GREEN_DIM: egui::Color32 = egui::Color32::from_rgb(18, 51, 33);
const REDT: egui::Color32 = egui::Color32::from_rgb(255, 138, 138);
const LINE: egui::Color32 = egui::Color32::from_rgb(52, 59, 64);
const SURFACE: egui::Color32 = egui::Color32::from_rgb(16, 18, 20);
const RAIL: egui::Color32 = egui::Color32::from_rgb(12, 14, 16);
const CONTROL: egui::Color32 = egui::Color32::from_rgb(24, 28, 31);
const CONTROL_EDGE: egui::Color32 = egui::Color32::from_rgb(102, 114, 122);
const TEXT: egui::Color32 = egui::Color32::from_rgb(243, 245, 246);
const MUTED: egui::Color32 = egui::Color32::from_rgb(174, 184, 191);
const FOCUS: egui::Color32 = egui::Color32::from_rgb(182, 246, 208);

/// Format a Unix timestamp as "YYYY-MM-DD HH:MM UTC" (history rail).
fn fmt_ts(ts: i64) -> String {
    let days = ts.div_euclid(86_400);
    let secs = ts.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    if m <= 2 {
        y += 1;
    }
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02} UTC",
        secs / 3600,
        (secs % 3600) / 60
    )
}

/// Overwrite the user file at `path` with `new`, safely: a
/// `<name>.bak` backup of the current content is written beside
/// it first, then the new content lands via temp file + rename
/// in the same folder (see `paths::atomic_write`), so a crash
/// mid-apply can never leave a half-written file and the
/// original is always recoverable from the `.bak`. Returns
/// false — the file is skipped — when either step fails.
fn replace_write(path: &std::path::Path, new: &str) -> bool {
    let mut bak = path.as_os_str().to_owned();
    bak.push(".bak");
    if std::fs::copy(path, std::path::PathBuf::from(bak)).is_err() {
        return false;
    }
    paths::atomic_write(path, new.as_bytes()).is_ok()
}

impl App {
    fn timers_ui(&mut self, ui: &mut egui::Ui) {
        let any_running = self.timers.sw_since.is_some()
            || self.timers.cd_since.is_some()
            || self.timers.pomo_since.is_some();
        if any_running {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        let big = |ui: &mut egui::Ui, s: String| {
            ui.label(egui::RichText::new(s).size(40.0).strong());
        };
        ui.heading("Stopwatch");
        let sw = self.timers.sw_elapsed
            + self
                .timers
                .sw_since
                .map(|t| t.elapsed())
                .unwrap_or_default();
        big(ui, fmt_clock(sw.as_secs()));
        ui.horizontal_wrapped(|ui| {
            if self.timers.sw_since.is_some() {
                if ui.button("Pause").clicked() {
                    self.timers.sw_elapsed = sw;
                    self.timers.sw_since = None;
                }
            } else if ui.button("Start").clicked() {
                self.timers.sw_since = Some(Instant::now());
            }
            if ui.button("Reset").clicked() {
                self.timers.sw_since = None;
                self.timers.sw_elapsed = Duration::ZERO;
            }
        });
        ui.add_space(16.0);
        ui.separator();
        ui.heading("Countdown");
        ui.horizontal_wrapped(|ui| {
            ui.label("Minutes:");
            ui.add(egui::TextEdit::singleline(&mut self.timers.cd_minutes).desired_width(60.0));
            if ui.button("Set").clicked() {
                if let Ok(m) = self.timers.cd_minutes.trim().parse::<f64>() {
                    if m > 0.0 {
                        self.timers.cd_total = Duration::from_secs_f64(m * 60.0);
                        self.timers.cd_remaining = self.timers.cd_total;
                        self.timers.cd_since = None;
                        self.timers.cd_done = false;
                    }
                }
            }
        });
        if let Some(since) = self.timers.cd_since {
            let elapsed = since.elapsed();
            if elapsed >= self.timers.cd_remaining {
                self.timers.cd_remaining = Duration::ZERO;
                self.timers.cd_since = None;
                self.timers.cd_done = true;
            }
        }
        let cd_left = if let Some(since) = self.timers.cd_since {
            self.timers.cd_remaining.saturating_sub(since.elapsed())
        } else {
            self.timers.cd_remaining
        };
        big(ui, fmt_clock(cd_left.as_secs()));
        if self.timers.cd_done {
            ui.colored_label(egui::Color32::from_rgb(0xE5, 0x48, 0x4D), "Time is up!");
        }
        ui.horizontal_wrapped(|ui| {
            if self.timers.cd_since.is_some() {
                if ui.button("Pause").clicked() {
                    self.timers.cd_remaining = cd_left;
                    self.timers.cd_since = None;
                }
            } else if ui.button("Start").clicked() && cd_left > Duration::ZERO {
                self.timers.cd_since = Some(Instant::now());
                self.timers.cd_done = false;
            }
            if ui.button("Reset").clicked() {
                self.timers.cd_since = None;
                self.timers.cd_remaining = self.timers.cd_total;
                self.timers.cd_done = false;
            }
        });
        ui.add_space(16.0);
        ui.separator();
        ui.heading("Pomodoro (25 minutes work / 5 minutes break)");
        if let Some(since) = self.timers.pomo_since {
            if since.elapsed() >= self.timers.pomo_remaining {
                if self.timers.pomo_work {
                    self.timers.pomo_cycles += 1;
                    self.timers.pomo_work = false;
                    self.timers.pomo_remaining = Duration::from_secs(5 * 60);
                } else {
                    self.timers.pomo_work = true;
                    self.timers.pomo_remaining = Duration::from_secs(25 * 60);
                }
                self.timers.pomo_since = Some(Instant::now());
            }
        }
        let pomo_left = if let Some(since) = self.timers.pomo_since {
            self.timers.pomo_remaining.saturating_sub(since.elapsed())
        } else {
            self.timers.pomo_remaining
        };
        ui.label(if self.timers.pomo_work {
            "Focus time"
        } else {
            "Break time"
        });
        big(ui, fmt_clock(pomo_left.as_secs()));
        ui.label(format!(
            "Completed work sessions: {}",
            self.timers.pomo_cycles
        ));
        ui.horizontal_wrapped(|ui| {
            if self.timers.pomo_since.is_some() {
                if ui.button("Pause").clicked() {
                    self.timers.pomo_remaining = pomo_left;
                    self.timers.pomo_since = None;
                }
            } else if ui.button("Start").clicked() {
                self.timers.pomo_since = Some(Instant::now());
            }
            if ui.button("Reset").clicked() {
                self.timers.pomo_since = None;
                self.timers.pomo_work = true;
                self.timers.pomo_remaining = Duration::from_secs(25 * 60);
                self.timers.pomo_cycles = 0;
            }
        });
    }
}

#[cfg(all(windows, feature = "stack-floor-diagnostic"))]
fn main() -> eframe::Result<()> {
    stack_floor::run()
}

#[cfg(not(feature = "stack-floor-diagnostic"))]
fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        std::process::exit(cli(&args));
    }
    // Single instance for window launches: a second window would
    // race the first one's settings/session files (last save
    // wins). The guard is held until the window closes. CLI runs
    // never claim it (they exit above); --clean/--uninstall only
    // probe it and refuse while it is held.
    let _instance = match devtexttools::win32::acquire_single_instance() {
        Some(guard) => guard,
        None => {
            println!("DevTextTools is already running.");
            return Ok(());
        }
    };
    // Restore the window's last position/size (saved in the
    // settings file); a fresh install opens at the default size.
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("DevTextTools — every text & dev tool, offline")
        .with_icon(std::sync::Arc::new(egui::IconData {
            rgba: include_bytes!("../assets/icon-64.rgba").to_vec(),
            width: 64,
            height: 64,
        }))
        // Floor: below this the toolbars and editors would start to
        // clip, so the window simply refuses to shrink any further.
        .with_min_inner_size(ui_layout::MIN_CLIENT)
        .with_clamp_size_to_monitor_size(true);
    viewport = match saved_window_geom() {
        Some((x, y, w, h)) => viewport
            .with_inner_size([w, h])
            .with_position(egui::Pos2::new(x, y)),
        None => viewport.with_inner_size(ui_layout::DEFAULT_CLIENT),
    };
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "DevTextTools",
        options,
        Box::new(|cc| {
            configure_style(&cc.egui_ctx);
            configure_fonts(&cc.egui_ctx);
            Ok(Box::new(App::default()))
        }),
    )
}

/// CLI parity with the GUI:
///   devtexttools --list
///   devtexttools <tool-id> [--param <value>]   (input read from stdin)
///   devtexttools --search <word>
fn cli(args: &[String]) -> i32 {
    // `--json` is a modifier, valid with any command: lift it out
    // first. It is never lifted when it directly follows `--param`
    // (there it is the parameter's value, not a flag).
    let mut json = false;
    let mut rest: Vec<String> = Vec::new();
    let mut after_param = false;
    for a in args {
        if after_param {
            rest.push(a.clone());
            after_param = false;
        } else if a == "--param" {
            after_param = true;
            rest.push(a.clone());
        } else if a == "--json" {
            json = true;
        } else {
            rest.push(a.clone());
        }
    }
    let args = &rest[..];
    if args.is_empty() {
        eprintln!("Usage: DevTextTools --help");
        return 2;
    }
    if args[0] == "--version" || args[0] == "version" {
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "name": "DevTextTools",
                    "version": env!("CARGO_PKG_VERSION"),
                })
            );
        } else {
            println!("DevTextTools {}", env!("CARGO_PKG_VERSION"));
        }
        return 0;
    }
    if args[0] == "--clean" || args[0] == "--uninstall" {
        return cli_purge(&args[1..], args[0] == "--uninstall", json);
    }
    if args[0] == "--list" || args[0] == "list" {
        for op in all_ops() {
            println!("{:<28} [{}] {}", op.id, op.category, op.name);
        }
        println!("\n{} tools total.", all_ops().len());
        return 0;
    }
    if args[0] == "--search" || args[0] == "search" {
        let q = args.get(1).map(|s| s.to_lowercase()).unwrap_or_default();
        for op in all_ops() {
            if op.name.to_lowercase().contains(&q)
                || op.id.contains(&q)
                || op.description.to_lowercase().contains(&q)
            {
                println!("{:<28} [{}] {}", op.id, op.category, op.name);
            }
        }
        return 0;
    }
    if args[0] == "--help" || args[0] == "help" || args[0] == "-h" {
        println!("DevTextTools — every text & dev tool, offline.\n\nNo arguments: opens the window.\n--list                   list all tools\n--search <word>          find tools\n--version                print the version\n<tool-id> [--param X]    run a tool, text in via stdin, result to stdout\n--json                   with a tool run, --version or --clean/--uninstall: print the result as one JSON object\n--clean                  remove DevTextTools' own files (settings + saved session) from its data folder\n--uninstall              same as --clean; the program files themselves are removed by deleting the portable folder or via the installer\n  purge modifiers: --dry-run previews without removing anything, --silent skips the confirmation prompt");
        return 0;
    }
    if args[0] == "pdf-merge" {
        // DevTextTools pdf-merge <output.pdf> <in1.pdf> <in2.pdf> [...]
        if args.len() < 4 {
            eprintln!("Usage: DevTextTools pdf-merge <output.pdf> <in1.pdf> <in2.pdf> [...]");
            return 2;
        }
        let out = std::path::PathBuf::from(&args[1]);
        let inputs: Vec<std::path::PathBuf> =
            args[2..].iter().map(std::path::PathBuf::from).collect();
        return match devtexttools::pdf::pdf_merge(&inputs, &out) {
            Ok(report) => {
                println!("{report}");
                0
            }
            Err(e) => {
                eprintln!("Error: {e}");
                1
            }
        };
    }
    if args[0] == "pdf-split" {
        // DevTextTools pdf-split <in.pdf> [output folder]
        if args.len() < 2 {
            eprintln!("Usage: DevTextTools pdf-split <in.pdf> [output folder]");
            return 2;
        }
        let input = std::path::PathBuf::from(&args[1]);
        let outdir = args
            .get(2)
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        return match devtexttools::pdf::pdf_split(&input, &outdir) {
            Ok(report) => {
                println!("{report}");
                0
            }
            Err(e) => {
                eprintln!("Error: {e}");
                1
            }
        };
    }
    let id = &args[0];
    let mut param = String::new();
    let mut k = 1;
    while k < args.len() {
        if args[k] == "--param" {
            if let Some(v) = args.get(k + 1) {
                param = v.clone();
                k += 2;
                continue;
            }
        }
        k += 1;
    }
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        eprintln!("Could not read input from stdin");
        return 2;
    }
    // stdin input usually ends with a newline the user didn't mean as content for line tools; keep it — ops trim where it matters.
    match run_op(id, input.trim_end_matches(['\n', '\r']), &param) {
        Ok(out) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({"ok": true, "tool": id, "output": out})
                );
            } else {
                println!("{out}");
            }
            0
        }
        Err(e) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({"ok": false, "tool": id, "error": e})
                );
            } else {
                eprintln!("Error: {e}");
            }
            1
        }
    }
}

/// `--clean` / `--uninstall`: remove DevTextTools' own files
/// (settings + saved work session) from the current data folder
/// — nothing else is ever touched. Refuses while the window is
/// open (the running instance holds the single-instance mutex).
/// Without `--silent` it asks on stdin first (an empty answer,
/// EOF, or anything but y/yes aborts); `--dry-run` only reports.
fn cli_purge(args: &[String], uninstall: bool, json: bool) -> i32 {
    let action = if uninstall { "uninstall" } else { "clean" };
    let mut dry_run = false;
    let mut silent = false;
    for a in args {
        match a.as_str() {
            "--dry-run" => dry_run = true,
            "--silent" => silent = true,
            other => {
                eprintln!(
                    "Unknown {action} option '{other}'. Usage: DevTextTools --{action} [--dry-run] [--silent] [--json]"
                );
                return 2;
            }
        }
    }
    let fail = |msg: &str| -> i32 {
        if json {
            println!(
                "{}",
                serde_json::json!({"ok": false, "action": action, "error": msg})
            );
        } else {
            eprintln!("Error: {msg}");
        }
        1
    };
    if devtexttools::win32::another_instance_running() {
        return fail("DevTextTools is running — close the window first, then try again.");
    }
    let dir = paths::data_dir();
    let candidates = paths::purge_candidates(&dir);
    let names: Vec<String> = candidates
        .iter()
        .map(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
        .collect();
    if candidates.is_empty() {
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "action": action,
                    "dry_run": dry_run,
                    "data_dir": dir.display().to_string(),
                    "removed": [],
                })
            );
        } else {
            println!(
                "Nothing to remove — no DevTextTools files in {}",
                dir.display()
            );
            if uninstall {
                println!("To remove the program itself: delete the portable folder, or run the installer's Uninstall.exe.");
            }
        }
        return 0;
    }
    if dry_run {
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "action": action,
                    "dry_run": true,
                    "data_dir": dir.display().to_string(),
                    "would_remove": names,
                })
            );
        } else {
            println!(
                "Dry run — would remove {} file(s) from {}:",
                candidates.len(),
                dir.display()
            );
            for n in &names {
                println!("  {n}");
            }
        }
        return 0;
    }
    if !silent {
        eprintln!(
            "This removes {} DevTextTools file(s) from {}:",
            candidates.len(),
            dir.display()
        );
        for n in &names {
            eprintln!("  {n}");
        }
        eprint!("Continue? [y/N] ");
        let _ = std::io::Write::flush(&mut std::io::stderr());
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        if !matches!(line.trim().to_lowercase().as_str(), "y" | "yes") {
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": false,
                        "action": action,
                        "error": "not confirmed — nothing removed",
                    })
                );
            } else {
                println!("Aborted — nothing removed.");
            }
            return 0;
        }
    }
    let mut removed: Vec<String> = Vec::new();
    for (p, n) in candidates.iter().zip(names.iter()) {
        match std::fs::remove_file(p) {
            Ok(()) => removed.push(n.clone()),
            Err(e) => return fail(&format!("could not remove {n}: {e}")),
        }
    }
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "action": action,
                "dry_run": false,
                "data_dir": dir.display().to_string(),
                "removed": removed,
            })
        );
    } else {
        println!("Removed {} file(s): {}", removed.len(), removed.join(", "));
        if uninstall {
            println!("DevTextTools' data is gone. To remove the program itself: delete the portable folder, or run the installer's Uninstall.exe.");
        }
    }
    0
}

/// Retain each successfully read system font once for the GUI process.
/// epaint 0.33 clones owned FontData bytes into its parser, but borrows
/// static bytes directly. Keep the original bytes in safe static storage.
/// A failed read is not cached, so a later configuration may retry.
#[cfg(windows)]
fn cached_font_bytes(
    cache: &'static OnceLock<Vec<u8>>,
    load: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<&'static [u8]> {
    if cache.get().is_none() {
        if let Some(bytes) = load() {
            // A concurrent successful initializer, if any, owns the cache;
            // the unused Vec is dropped by the ordinary Result path.
            let _ = cache.set(bytes);
        }
    }
    cache.get().map(Vec::as_slice)
}

/// The fonts bundled with egui have no glyphs for the fancy-text ranges
/// (mathematical letters, circled letters) or for a few symbols (check mark,
/// arrows), so those drew as empty boxes in the field test. On Windows, add
/// Segoe UI Symbol (and Emoji) as fallback fonts — they ship with Windows.
#[cfg(windows)]
fn configure_fonts(ctx: &egui::Context) {
    static CASCADIA_MONO: OnceLock<Vec<u8>> = OnceLock::new();
    static CASCADIA_CODE: OnceLock<Vec<u8>> = OnceLock::new();
    static CONSOLAS: OnceLock<Vec<u8>> = OnceLock::new();
    static SEGOE_UI: OnceLock<Vec<u8>> = OnceLock::new();
    static SEGOE_SYMBOL: OnceLock<Vec<u8>> = OnceLock::new();
    static SEGOE_EMOJI: OnceLock<Vec<u8>> = OnceLock::new();

    let mut fonts = egui::FontDefinitions::default();
    let mut added = false;
    // Terminal design: prefer a monospace UI font (Cascadia Mono ships with
    // Windows Terminal / Windows 11; Consolas is on every Windows).
    let mut mono_names: Vec<String> = Vec::new();
    for (name, path, cache) in [
        (
            "cascadia-mono",
            "C:\\Windows\\Fonts\\CascadiaMono.ttf",
            &CASCADIA_MONO,
        ),
        (
            "cascadia-code",
            "C:\\Windows\\Fonts\\CascadiaCode.ttf",
            &CASCADIA_CODE,
        ),
        ("consolas", "C:\\Windows\\Fonts\\consola.ttf", &CONSOLAS),
    ] {
        if let Some(bytes) = cached_font_bytes(cache, || std::fs::read(path).ok()) {
            fonts.font_data.insert(
                name.to_owned(),
                std::sync::Arc::new(egui::FontData::from_static(bytes)),
            );
            mono_names.push(name.to_owned());
            added = true;
        }
    }
    if !mono_names.is_empty() {
        let fam = fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default();
        for n in mono_names.iter().rev() {
            fam.insert(0, n.clone());
        }
    }
    if let Some(bytes) = cached_font_bytes(&SEGOE_UI, || {
        std::fs::read(r"C:\Windows\Fonts\segoeui.ttf").ok()
    }) {
        fonts.font_data.insert(
            "segoe-ui".into(),
            std::sync::Arc::new(egui::FontData::from_static(bytes)),
        );
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe-ui".into());
        added = true;
    }
    for (name, path, cache) in [
        (
            "segoe-symbol",
            "C:\\Windows\\Fonts\\seguisym.ttf",
            &SEGOE_SYMBOL,
        ),
        (
            "segoe-emoji",
            "C:\\Windows\\Fonts\\seguiemj.ttf",
            &SEGOE_EMOJI,
        ),
    ] {
        if let Some(bytes) = cached_font_bytes(cache, || std::fs::read(path).ok()) {
            fonts.font_data.insert(
                name.to_owned(),
                std::sync::Arc::new(egui::FontData::from_static(bytes)),
            );
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts
                    .families
                    .entry(family)
                    .or_default()
                    .push(name.to_owned());
            }
            added = true;
        }
    }
    if added {
        ctx.set_fonts(fonts);
    }
}

#[cfg(not(windows))]
fn configure_fonts(_ctx: &egui::Context) {}

fn configure_style(ctx: &egui::Context) {
    // Approved native workbench: AMOLED canvas, graphite controls,
    // proportional UI chrome and the distinctive CalcDex green.
    // The approved palette is application-owned. Bind the dark style explicitly
    // so a system theme event after creation cannot switch to default widgets.
    ctx.set_theme(egui::ThemePreference::Dark);
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = egui::Color32::BLACK;
    visuals.window_fill = SURFACE;
    visuals.extreme_bg_color = egui::Color32::from_rgb(8, 10, 12);
    visuals.faint_bg_color = RAIL;
    visuals.override_text_color = Some(TEXT);
    visuals.weak_text_color = Some(MUTED);
    visuals.selection.bg_fill = GREEN_DIM;
    visuals.selection.stroke = egui::Stroke::new(2.0_f32, FOCUS);
    visuals.hyperlink_color = GREEN;
    for w in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        w.corner_radius = egui::CornerRadius::same(4);
        w.fg_stroke.color = TEXT;
    }
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, LINE);
    visuals.widgets.inactive.bg_fill = CONTROL;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, CONTROL_EDGE);
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(38, 45, 50);
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, FOCUS);
    visuals.widgets.active.bg_fill = GREEN_DIM;
    visuals.widgets.active.bg_stroke = egui::Stroke::new(2.0_f32, FOCUS);
    visuals.widgets.open.bg_fill = GREEN_DIM;
    visuals.widgets.open.bg_stroke = egui::Stroke::new(1.0_f32, GREEN);
    visuals.window_corner_radius = egui::CornerRadius::same(4);
    visuals.menu_corner_radius = egui::CornerRadius::same(4);
    // Buttons use weak_bg_fill; honor the same surfaces in every widget state.
    visuals.widgets.noninteractive.weak_bg_fill = RAIL;
    visuals.widgets.inactive.weak_bg_fill = CONTROL;
    visuals.widgets.hovered.weak_bg_fill = visuals.widgets.hovered.bg_fill;
    visuals.widgets.active.weak_bg_fill = GREEN_DIM;
    visuals.widgets.open.weak_bg_fill = GREEN_DIM;
    let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 6.0);
    style.spacing.interact_size.y = 29.0;
    style
        .text_styles
        .insert(egui::TextStyle::Heading, egui::FontId::proportional(20.0));
    style
        .text_styles
        .insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
    style
        .text_styles
        .insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
    style
        .text_styles
        .insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
    style
        .text_styles
        .insert(egui::TextStyle::Monospace, egui::FontId::monospace(14.0));
    ctx.set_style_of(egui::Theme::Dark, style);
}

#[derive(PartialEq, Clone, Copy, Debug)]
enum View {
    Tools,
    Timers,
    Pipelines,
    RegexLab,
    Replace,
    JsonTree,
}

/// Project find & replace results: (file, match count, sample lines).
/// One work tab in the Tools view: its own tool + input/parameter/output.
#[derive(Clone, Default)]
struct WorkTab {
    tool: Option<usize>,
    input: String,
    param: String,
    output: String,
    /// Sticky for this tab after a sensitive tool is used; switching tools
    /// must not make earlier secrets eligible for session persistence.
    private: bool,
}

#[derive(Default)]
struct Timers {
    sw_since: Option<Instant>,
    sw_elapsed: Duration,
    cd_minutes: String,
    cd_since: Option<Instant>,
    cd_remaining: Duration,
    cd_total: Duration,
    cd_done: bool,
    pomo_work: bool,
    pomo_since: Option<Instant>,
    pomo_remaining: Duration,
    pomo_cycles: u32,
}

/// One recorded run for the History rail (Terminal design).
#[derive(Clone)]
struct HistEntry {
    ts: i64,
    tool: usize,
    input: String,
    param: String,
    output: String,
}

struct App {
    view: View,
    history: Vec<HistEntry>,
    show_history: bool,
    navigation_open: bool,
    compact_navigation_open: bool,
    compact_output: bool,
    startup_geometry_checked: bool,
    timers: Timers,
    active_cat: String,
    ops: Vec<Op>,
    search: String,
    selected: Option<usize>,
    input: String,
    param: String,
    output: String,
    status: String,
    favorites: Vec<String>,
    recents: Vec<String>,
    settings_dirty: bool,
    launcher_open: bool,
    launcher_focus: bool,
    launcher_query: String,
    launcher_sel: usize,
    pipe_steps: Vec<(String, String)>,
    pipe_name: String,
    saved_pipes: Vec<(String, Vec<(String, String)>)>,
    pipe_input: String,
    pipe_output: String,
    lab_pattern: String,
    lab_text: String,
    lab_icase: bool,
    tabs: Vec<WorkTab>,
    tab_active: usize,
    undo_stack: Vec<(String, String, String)>,
    redo_stack: Vec<(String, String, String)>,
    snippets: Vec<(String, String)>,
    snip_sel: usize,
    snip_name: String,
    saved_regex: Vec<(String, String)>,
    lab_sel: usize,
    lab_name: String,
    paste_autorun: bool,
    autorun_pending: bool,
    tree_text: String,
    tree_path: String,
    rep_folder: String,
    rep_find: String,
    rep_replace: String,
    rep_exts: String,
    rep_regex: bool,
    rep_hits: RepHits,
    rep_note: String,
    rep_key: String,
    /// Last known window rectangle (x, y, inner w, inner h),
    /// persisted in the settings file and restored on launch.
    window_geom: Option<[f32; 4]>,
    /// True when the settings file on disk belongs to a newer
    /// DevTextTools: saving is disabled (see `parse_settings`).
    settings_future_schema: bool,
    /// Fingerprint of the last saved work session + when it was
    /// saved — the autosave debounce for crash recovery.
    session_hash: u64,
    session_last_save: Instant,
}

impl Default for App {
    fn default() -> Self {
        let ops = all_ops();
        let settings = load_settings(&ops);
        let purge_sensitive_history = settings.purged_sensitive_history;
        let initial_tool = ops.iter().position(|op| op.id == "dev-json-pretty");
        let history: Vec<HistEntry> = settings
            .history
            .iter()
            .filter_map(|(ts, id, i, p, o)| {
                ops.iter().position(|op| op.id == id).map(|tool| HistEntry {
                    ts: *ts,
                    tool,
                    input: i.clone(),
                    param: p.clone(),
                    output: o.clone(),
                })
            })
            .collect();
        let mut app = App {
            favorites: settings.favorites,
            recents: settings.recents,
            saved_pipes: settings.pipes,
            snippets: settings.snippets,
            saved_regex: settings.regexes,
            paste_autorun: settings.autorun,
            snip_sel: 0,
            snip_name: String::new(),
            lab_sel: 0,
            lab_name: String::new(),
            autorun_pending: false,
            tree_text: String::new(),
            tree_path: String::new(),
            rep_folder: String::new(),
            rep_find: String::new(),
            rep_replace: String::new(),
            rep_exts: String::new(),
            rep_regex: false,
            rep_hits: Vec::new(),
            rep_note: String::new(),
            rep_key: String::new(),
            settings_dirty: purge_sensitive_history,
            history,
            show_history: false,
            navigation_open: true,
            compact_navigation_open: false,
            compact_output: false,
            startup_geometry_checked: false,
            launcher_open: false,
            launcher_focus: false,
            launcher_query: String::new(),
            launcher_sel: 0,
            pipe_steps: Vec::new(),
            pipe_name: String::new(),
            pipe_input: String::new(),
            pipe_output: String::new(),
            lab_pattern: String::new(),
            lab_text: String::new(),
            lab_icase: false,
            tabs: vec![WorkTab {
                tool: initial_tool,
                ..Default::default()
            }],
            tab_active: 0,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            active_cat: initial_tool
                .and_then(|i| ops.get(i))
                .map(|o| o.category.to_string())
                .unwrap_or_default(),
            view: View::Tools,
            timers: Timers {
                pomo_work: true,
                pomo_remaining: Duration::from_secs(25 * 60),
                ..Default::default()
            },
            ops,
            search: String::new(),
            // Open on the familiar high-value action, not the first registry
            // entry (which is an implementation-order detail).
            selected: initial_tool,
            input: String::new(),
            param: String::new(),
            output: String::new(),
            status: String::new(),
            window_geom: settings.window,
            settings_future_schema: settings.future_schema,
            session_hash: 0,
            session_last_save: Instant::now(),
        };
        if app.settings_future_schema {
            app.status = "⚠ Your settings file was written by a newer DevTextTools — started with defaults; the file was left untouched.".into();
        }
        // Restore the work session (tabs + active view) saved by
        // the previous run — including after a crash or power cut.
        if let Ok(text) = std::fs::read_to_string(session_path()) {
            if let Some((tabs, active, view)) = parse_session(&text, &app.ops) {
                app.tabs = tabs;
                app.tab_active = active;
                app.view = view;
                let tab = app.tabs[active].clone();
                app.selected = tab.tool;
                app.input = tab.input;
                app.param = tab.param;
                app.output = tab.output;
                if let Some(idx) = app.selected {
                    app.active_cat = app.ops[idx].category.to_string();
                }
            }
        }
        app.session_hash = app.session_fingerprint();
        if app.tabs.iter().any(|tab| tab.private) {
            // Remove credentials written by older versions as soon as we
            // detect them, not only after the user edits the session.
            app.save_session();
            app.session_hash = app.session_fingerprint();
        }
        app
    }
}

/// Measured minimum width of a button showing `text`: the label's
/// laid-out width plus the button's own horizontal padding and a
/// small safety margin, so a row built from these minimums can
/// never push a button off the edge of the window.
fn btn_min_width(ui: &egui::Ui, text: &str) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let text_w = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, egui::Color32::WHITE)
        .size()
        .x;
    text_w + ui.spacing().button_padding.x * 2.0 + 8.0
}

/// Where DevTextTools keeps its settings file (favorites, recents,
/// saved pipelines, history). Since v0.8.0 that is `settings.txt`
/// inside the portable `data/` folder beside the executable —
/// see `devtexttools::paths` for the resolution order and the
/// one-way copy migration from the pre-v0.8.0 per-user location
/// (`%LOCALAPPDATA%\DevTextTools\` on Windows).
fn settings_path() -> std::path::PathBuf {
    paths::data_file("settings.txt")
}

/// Where the saved work session lives (work tabs + active view),
/// restored on the next launch — including after a crash.
fn session_path() -> std::path::PathBuf {
    paths::data_file("session.txt")
}

/// The settings format version this build writes. A file with no
/// `schema_version` line is version 0 (every release before
/// v0.8.0); the loader migrates it in memory and the next save
/// stamps version 1.
const SETTINGS_SCHEMA_VERSION: u32 = 1;

/// The session file format version this build writes.
const SESSION_SCHEMA_VERSION: u32 = 1;

/// A stored window rectangle (x, y, inner width, inner height) is
/// only trusted inside sane bounds — a corrupt or hand-edited
/// settings file must never open the window off-screen or at a
/// nonsense size.
fn valid_window_geom(g: [f32; 4]) -> bool {
    let (x, y, w, h) = (g[0], g[1], g[2], g[3]);
    x.is_finite()
        && y.is_finite()
        && w.is_finite()
        && h.is_finite()
        && (-10_000.0..=10_000.0).contains(&x)
        && (-10_000.0..=10_000.0).contains(&y)
        && (320.0..=7_680.0).contains(&w)
        && (240.0..=4_320.0).contains(&h)
}

/// Parse one `win` settings line's four fields, range-checked.
fn parse_window_geom(mut parts: std::str::Split<'_, char>) -> Option<[f32; 4]> {
    let g = [
        parts.next()?.parse::<f32>().ok()?,
        parts.next()?.parse::<f32>().ok()?,
        parts.next()?.parse::<f32>().ok()?,
        parts.next()?.parse::<f32>().ok()?,
    ];
    valid_window_geom(g).then_some(g)
}

/// The window rectangle saved in the settings file, if any —
/// read directly (before the full settings load) so `main` can
/// open the window where the user left it.
fn saved_window_geom() -> Option<(f32, f32, f32, f32)> {
    let text = std::fs::read_to_string(settings_path()).ok()?;
    for line in text.lines() {
        let mut parts = line.split('\t');
        if parts.next() == Some("win") {
            return parse_window_geom(parts).map(|g| (g[0], g[1], g[2], g[3]));
        }
    }
    None
}

/// Short names for the views, used by the session file.
fn view_name(v: View) -> &'static str {
    match v {
        View::Tools => "tools",
        View::Timers => "timers",
        View::Pipelines => "pipelines",
        View::RegexLab => "regex",
        View::Replace => "replace",
        View::JsonTree => "json",
    }
}

/// Inverse of `view_name`.
fn view_from_name(s: &str) -> Option<View> {
    match s {
        "tools" => Some(View::Tools),
        "timers" => Some(View::Timers),
        "pipelines" => Some(View::Pipelines),
        "regex" => Some(View::RegexLab),
        "replace" => Some(View::Replace),
        "json" => Some(View::JsonTree),
        _ => None,
    }
}

/// Serialize the work session (work tabs + active tab + view) —
/// the state that lets the next launch reopen exactly where this
/// one left off. Same tab-separated + `esc` line format as the
/// settings file.
fn serialize_session(tabs: &[WorkTab], active: usize, view: View, ops: &[Op]) -> String {
    let mut out = String::new();
    out.push_str(&format!("schema_version\t{SESSION_SCHEMA_VERSION}\n"));
    out.push_str(&format!("view\t{}\n", view_name(view)));
    out.push_str(&format!("active\t{active}\n"));
    for tab in tabs {
        let id = tab
            .tool
            .and_then(|i| ops.get(i))
            .map(|o| o.id)
            .unwrap_or("-");
        let private = tab.private || sensitive_tool_id(id);
        let (input, param, output) = if private {
            ("", "", "")
        } else {
            (tab.input.as_str(), tab.param.as_str(), tab.output.as_str())
        };
        out.push_str(&format!(
            "tab\t{id}\t{}\t{}\t{}\n",
            esc(input),
            esc(param),
            esc(output)
        ));
    }
    out
}

/// Parse a session file. Returns None — start fresh — when the
/// file is empty, corrupt, holds no tabs, or was written by a
/// newer format version. Never panics on bad content.
fn parse_session(text: &str, ops: &[Op]) -> Option<(Vec<WorkTab>, usize, View)> {
    let mut tabs: Vec<WorkTab> = Vec::new();
    let mut active = 0usize;
    let mut view = View::Tools;
    for line in text.lines() {
        let mut parts = line.split('\t');
        match parts.next() {
            Some("schema_version") => {
                let v = parts.next().and_then(|s| s.parse::<u32>().ok());
                if v > Some(SESSION_SCHEMA_VERSION) {
                    return None;
                }
            }
            Some("view") => {
                if let Some(v) = parts.next().and_then(view_from_name) {
                    view = v;
                }
            }
            Some("active") => {
                if let Some(n) = parts.next().and_then(|s| s.parse::<usize>().ok()) {
                    active = n;
                }
            }
            Some("tab") => {
                let id = parts.next().unwrap_or("-");
                let tool = if id == "-" {
                    None
                } else {
                    ops.iter().position(|o| o.id == id)
                };
                let sensitive = sensitive_tool_id(id);
                let input = parts.next().map(unesc).unwrap_or_default();
                let param = parts.next().map(unesc).unwrap_or_default();
                let output = parts.next().map(unesc).unwrap_or_default();
                let private =
                    sensitive && (!input.is_empty() || !param.is_empty() || !output.is_empty());
                tabs.push(WorkTab {
                    tool,
                    input: if sensitive { String::new() } else { input },
                    param: if sensitive { String::new() } else { param },
                    output: if sensitive { String::new() } else { output },
                    private,
                });
            }
            _ => {}
        }
    }
    if tabs.is_empty() {
        return None;
    }
    active = active.min(tabs.len() - 1);
    Some((tabs, active, view))
}

/// FNV-1a step for the session change fingerprint.
fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

type SavedPipes = Vec<(String, Vec<(String, String)>)>;

#[derive(Default)]
struct Settings {
    favorites: Vec<String>,
    recents: Vec<String>,
    pipes: SavedPipes,
    snippets: Vec<(String, String)>,
    regexes: Vec<(String, String)>,
    autorun: bool,
    history: Vec<(i64, String, String, String, String)>,
    /// True when sensitive history was found and discarded during load.
    purged_sensitive_history: bool,
    /// The `schema_version` found in the file (0 = no line =
    /// pre-v0.8.0 format, migrated in memory on load).
    schema_version: u32,
    /// True when the file was written by a NEWER DevTextTools
    /// (schema_version above this build's): the rest of the file
    /// was not read, defaults are in use, and saving is disabled
    /// so the newer file is never overwritten.
    future_schema: bool,
    /// Last window rectangle (x, y, inner w, inner h), if saved.
    window: Option<[f32; 4]>,
}

/// Escape a value for one settings line (backslash scheme).
fn esc(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\u{1}', "\\x01")
}

/// Inverse of `esc`.
fn unesc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('x') => {
                // only \x01 is produced by esc; swallow the two digits
                let _ = chars.next();
                let _ = chars.next();
                out.push('\u{1}');
            }
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// Load favorites / recents / pipelines / snippets / saved patterns.
/// Unknown tool ids are dropped.
fn load_settings(ops: &[Op]) -> Settings {
    match std::fs::read_to_string(settings_path()) {
        Ok(text) => parse_settings(&text, ops),
        Err(_) => Settings::default(),
    }
}

/// Parse the settings file text (split out from `load_settings`
/// so the schema migrations can be fixture-tested). Tolerant by
/// design: unknown lines are ignored, unknown tool ids dropped,
/// a corrupt file yields defaults rather than a crash.
fn parse_settings(text: &str, ops: &[Op]) -> Settings {
    let mut st = Settings::default();
    let known = |id: &str| ops.iter().any(|o| o.id == id);
    // Schema gate first: a file from a newer DevTextTools is
    // left completely alone (defaults + a warning) instead of
    // being half-read and later overwritten by this build.
    for line in text.lines() {
        let mut parts = line.split('\t');
        if parts.next() == Some("schema_version") {
            if let Some(v) = parts.next().and_then(|v| v.parse::<u32>().ok()) {
                st.schema_version = v;
            }
        }
    }
    if st.schema_version > SETTINGS_SCHEMA_VERSION {
        st.future_schema = true;
        return st;
    }
    {
        for line in text.lines() {
            let mut parts = line.split('\t');
            match parts.next() {
                Some("win") => {
                    st.window = parse_window_geom(parts);
                }
                Some("fav") => {
                    if let Some(id) = parts.next() {
                        if known(id) && !st.favorites.contains(&id.to_string()) {
                            st.favorites.push(id.to_string());
                        }
                    }
                }
                Some("recent") => {
                    if let Some(id) = parts.next() {
                        if known(id) && !st.recents.contains(&id.to_string()) {
                            st.recents.push(id.to_string());
                        }
                    }
                }
                Some("pipe") => {
                    if let Some(name) = parts.next() {
                        let steps: Vec<(String, String)> = parts
                            .filter_map(|s| {
                                let (id, param) = s.split_once('\u{1}')?;
                                if known(id) {
                                    Some((id.to_string(), param.to_string()))
                                } else {
                                    None
                                }
                            })
                            .collect();
                        if !steps.is_empty() {
                            st.pipes.push((name.to_string(), steps));
                        }
                    }
                }
                Some("snip") => {
                    if let (Some(name), Some(text)) = (parts.next(), parts.next()) {
                        st.snippets.push((name.to_string(), unesc(text)));
                    }
                }
                Some("regex") => {
                    if let (Some(name), Some(pat)) = (parts.next(), parts.next()) {
                        st.regexes.push((name.to_string(), unesc(pat)));
                    }
                }
                Some("autorun") => {
                    st.autorun = parts.next() == Some("1");
                }
                Some("hist") => {
                    if let (Some(ts), Some(id), Some(i), Some(pp), Some(o)) = (
                        parts.next(),
                        parts.next(),
                        parts.next(),
                        parts.next(),
                        parts.next(),
                    ) {
                        if known(id) && sensitive_tool_id(id) {
                            st.purged_sensitive_history = true;
                        } else if known(id) {
                            if let Ok(ts) = ts.parse::<i64>() {
                                st.history.push((
                                    ts,
                                    id.to_string(),
                                    unesc(i),
                                    unesc(pp),
                                    unesc(o),
                                ));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    st.recents.truncate(10);
    st
}

impl App {
    fn save_settings(&mut self) {
        // A settings file written by a newer DevTextTools is
        // never overwritten by this build (see parse_settings).
        if self.settings_future_schema {
            return;
        }
        let clean = |s: &str| s.replace(['\t', '\n', '\r', '\u{1}'], " ");
        let mut out = String::new();
        out.push_str(&format!("schema_version\t{SETTINGS_SCHEMA_VERSION}\n"));
        if let Some(g) = self.window_geom {
            out.push_str(&format!("win\t{}\t{}\t{}\t{}\n", g[0], g[1], g[2], g[3]));
        }
        for id in &self.favorites {
            out.push_str(&format!("fav\t{id}\n"));
        }
        for id in &self.recents {
            out.push_str(&format!("recent\t{id}\n"));
        }
        for (name, steps) in &self.saved_pipes {
            let step_text: Vec<String> = steps
                .iter()
                .map(|(id, param)| format!("{id}\u{1}{}", clean(param)))
                .collect();
            out.push_str(&format!(
                "pipe\t{}\t{}\n",
                clean(name),
                step_text.join("\t")
            ));
        }
        for (name, text) in &self.snippets {
            out.push_str(&format!("snip\t{}\t{}\n", clean(name), esc(text)));
        }
        for (name, pat) in &self.saved_regex {
            out.push_str(&format!("regex\t{}\t{}\n", clean(name), esc(pat)));
        }
        if self.paste_autorun {
            out.push_str("autorun\t1\n");
        }
        for h in self
            .history
            .iter()
            .filter(|h| !sensitive_tool_id(self.ops[h.tool].id))
            .take(20)
        {
            out.push_str(&format!(
                "hist\t{}\t{}\t{}\t{}\t{}\n",
                h.ts,
                self.ops[h.tool].id,
                esc(&h.input),
                esc(&h.param),
                esc(&h.output)
            ));
        }
        if let Err(e) = paths::atomic_write(&settings_path(), out.as_bytes()) {
            self.status = format!("⚠ Could not save settings: {e}");
        }
    }

    /// Change fingerprint of everything the session file holds
    /// (tabs, active tab, view) — the autosave saves only when
    /// this changes.
    fn session_fingerprint(&self) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        h = fnv(h, &(self.tab_active as u64).to_le_bytes());
        h = fnv(h, view_name(self.view).as_bytes());
        for tab in &self.tabs {
            h = fnv(
                h,
                &(tab.tool.map(|t| t as u64).unwrap_or(u64::MAX)).to_le_bytes(),
            );
            h = fnv(h, tab.input.as_bytes());
            h = fnv(h, tab.param.as_bytes());
            h = fnv(h, tab.output.as_bytes());
        }
        h
    }

    /// Save the work session (tabs + view) atomically, so the
    /// next launch — even after a crash — reopens with the work
    /// exactly as it stands now.
    fn save_session(&mut self) {
        self.stash_tab();
        let text = serialize_session(&self.tabs, self.tab_active, self.view, &self.ops);
        if let Err(e) = paths::atomic_write(&session_path(), text.as_bytes()) {
            self.status = format!("⚠ Could not save the work session: {e}");
        }
    }

    fn filtered(&self) -> Vec<usize> {
        let q = self.search.trim().to_lowercase();
        self.ops
            .iter()
            .enumerate()
            .filter(|(_, op)| {
                q.is_empty()
                    || op.name.to_lowercase().contains(&q)
                    || op.category.to_lowercase().contains(&q)
                    || op.description.to_lowercase().contains(&q)
                    || op.id.contains(&q)
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// The History rail (Terminal design): recent runs, newest first, each
    /// with a RE-OPEN that restores the tool, its input and its parameter.
    fn history_ui(&mut self, ui: &mut egui::Ui) {
        ui.label(
            egui::RichText::new(format!("HISTORY ({})", self.history.len()))
                .color(GREEN)
                .size(11.0),
        );
        ui.label("Recent runs, newest first. RE-OPEN loads the tool with its input and parameter restored.");
        let mut clear = false;
        let mut reopen: Option<usize> = None;
        if ui
            .add(egui::Button::new(
                egui::RichText::new("CLEAR HISTORY").color(REDT),
            ))
            .on_hover_text("Remove all history entries. This cannot be undone.")
            .clicked()
        {
            clear = true;
        }
        ui.separator();
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (n, h) in self.history.iter().enumerate() {
                let name = self.ops[h.tool].name;
                egui::Frame::new()
                    .stroke(egui::Stroke::new(1.0_f32, LINE))
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(fmt_ts(h.ts)).weak().small());
                            ui.label(egui::RichText::new(name).color(GREEN).small());
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .small_button("RE-OPEN")
                                        .on_hover_text(
                                            "Load this tool with the input and parameter it ran with.",
                                        )
                                        .clicked()
                                    {
                                        reopen = Some(n);
                                    }
                                },
                            );
                        });
                        let one = |s: &str| -> String {
                            s.chars().take(90).collect::<String>().replace('\n', " ")
                        };
                        ui.label(egui::RichText::new(format!("Input: {}", one(&h.input))).small());
                        ui.label(
                            egui::RichText::new(format!("Result: {}", one(&h.output))).small(),
                        );
                    });
                ui.add_space(6.0);
            }
        });
        if clear {
            self.history.clear();
            self.settings_dirty = true;
        }
        if let Some(n) = reopen {
            if let Some(h) = self.history.get(n).cloned() {
                self.snapshot();
                self.select_tool(h.tool);
                self.active_cat = self.ops[h.tool].category.to_string();
                self.input = h.input;
                self.param = h.param;
                self.output.clear();
                self.view = View::Tools;
                self.status = "Re-opened from history".into();
            }
        }
    }

    #[cfg(windows)]
    fn file_buttons(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Files / PDF…", |ui| {
            if ui
                .button("Open file → Input")
                .on_hover_text("Open a text file and load its contents into the Input box (up to 10 MB).")
                .clicked()
            {
                ui.close();
                if let Some(path) = rfd::FileDialog::new().pick_file() {
                    match std::fs::read(&path) {
                        Ok(bytes) => {
                            if bytes.len() > 10_000_000 {
                                self.status =
                                    "That file is over 10 MB — too big to load as text".into();
                            } else {
                                self.input = String::from_utf8_lossy(&bytes).into_owned();
                                self.status = format!("Loaded {}", path.display());
                            }
                        }
                        Err(e) => self.status = format!("⚠ Could not read the file: {e}"),
                    }
                }
            }
            if ui
                .button("Save output…")
                .on_hover_text("Save the Output box contents to a file.")
                .clicked()
            {
                ui.close();
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name("output.txt")
                    .save_file()
                {
                    match std::fs::write(&path, &self.output) {
                        Ok(()) => self.status = format!("Saved to {}", path.display()),
                        Err(e) => self.status = format!("⚠ Could not save: {e}"),
                    }
                }
            }
            if ui
                .button("Batch: run tool on files…")
                .on_hover_text("Run the selected tool on many files at once; one result file is written per input file.")
                .clicked()
            {
                ui.close();
                self.batch_run();
            }
            if ui
                .button("PDF path → Input")
                .on_hover_text("Put a PDF file's path in the Input box, for the PDF tools.")
                .clicked()
            {
                ui.close();
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("PDF", &["pdf"])
                    .pick_file()
                {
                    self.input = path.display().to_string();
                    self.status =
                        "PDF path loaded — pick PDF Info or PDF \u{2192} Text on the left, then Run"
                            .into();
                }
            }
            ui.separator();
            if ui
                .button("PDF Info…")
                .on_hover_text("Pick a PDF and show its page count, size and document details.")
                .clicked()
            {
                ui.close();
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("PDF", &["pdf"])
                    .pick_file()
                {
                    match devtexttools::pdf::pdf_info(&path.to_string_lossy()) {
                        Ok(r) => {
                            self.output = r;
                            self.status = "\u{2713} PDF info".into();
                        }
                        Err(e) => self.status = format!("⚠ {e}"),
                    }
                }
            }
            if ui
                .button("PDF \u{2192} Text…")
                .on_hover_text("Pick a PDF and extract its text into the Output box.")
                .clicked()
            {
                ui.close();
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("PDF", &["pdf"])
                    .pick_file()
                {
                    match devtexttools::pdf::pdf_extract_text(&path.to_string_lossy()) {
                        Ok(r) => {
                            self.output = r;
                            self.status = "\u{2713} Text extracted from PDF".into();
                        }
                        Err(e) => self.status = format!("⚠ {e}"),
                    }
                }
            }
            if ui
                .button("Merge PDFs…")
                .on_hover_text("Pick two or more PDFs and join them into one file.")
                .clicked()
            {
                ui.close();
                if let Some(files) = rfd::FileDialog::new()
                    .add_filter("PDF", &["pdf"])
                    .pick_files()
                {
                    if files.len() < 2 {
                        self.status = "Pick at least two PDFs to merge".into();
                    } else if let Some(out) = rfd::FileDialog::new()
                        .add_filter("PDF", &["pdf"])
                        .set_file_name("merged.pdf")
                        .save_file()
                    {
                        match devtexttools::pdf::pdf_merge(&files, &out) {
                            Ok(r) => self.status = format!("\u{2713} {r}"),
                            Err(e) => self.status = format!("⚠ {e}"),
                        }
                    }
                }
            }
            if ui
                .button("Split PDF…")
                .on_hover_text("Pick a PDF and split it into one file per page.")
                .clicked()
            {
                ui.close();
                if let Some(file) = rfd::FileDialog::new()
                    .add_filter("PDF", &["pdf"])
                    .pick_file()
                {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        match devtexttools::pdf::pdf_split(&file, &dir) {
                            Ok(r) => {
                                self.output = r;
                                self.status = "\u{2713} PDF split".into();
                            }
                            Err(e) => self.status = format!("⚠ {e}"),
                        }
                    }
                }
            }
        });
    }

    #[cfg(not(windows))]
    fn file_buttons(&mut self, _ui: &mut egui::Ui) {}

    fn editor(ui: &mut egui::Ui, label: &str, value: &mut String, key: &'static str, height: f32) {
        ui.label(egui::RichText::new(label).strong().size(15.0));
        egui::ScrollArea::vertical()
            .id_salt(key)
            .max_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let rows = ((height - 8.0) / 18.0).floor().max(3.0) as usize;
                ui.add(
                    egui::TextEdit::multiline(value)
                        .id(egui::Id::new(key))
                        .desired_rows(rows)
                        .desired_width(f32::INFINITY)
                        .code_editor(),
                );
            });
    }

    /// Remember the current (input, param, output) so Undo can restore it.
    fn snapshot(&mut self) {
        self.undo_stack
            .push((self.input.clone(), self.param.clone(), self.output.clone()));
        if self.undo_stack.len() > 50 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    fn undo(&mut self) {
        if let Some(prev) = self.undo_stack.pop() {
            let cur = (self.input.clone(), self.param.clone(), self.output.clone());
            self.redo_stack.push(cur);
            self.input = prev.0;
            self.param = prev.1;
            self.output = prev.2;
            self.status = "Undid the last action".into();
        }
    }

    fn redo(&mut self) {
        if let Some(next) = self.redo_stack.pop() {
            let cur = (self.input.clone(), self.param.clone(), self.output.clone());
            self.undo_stack.push(cur);
            self.input = next.0;
            self.param = next.1;
            self.output = next.2;
            self.status = "Redone".into();
        }
    }

    /// Keep the active work tab in sync with the visible fields.
    fn stash_tab(&mut self) {
        self.mark_active_tab_private_if_sensitive();
        if let Some(tab) = self.tabs.get_mut(self.tab_active) {
            tab.tool = self.selected;
            tab.input = self.input.clone();
            tab.param = self.param.clone();
            tab.output = self.output.clone();
        }
    }

    fn mark_active_tab_private_if_sensitive(&mut self) {
        let sensitive = self
            .selected
            .and_then(|idx| self.ops.get(idx))
            .is_some_and(|op| sensitive_tool_id(op.id));
        if sensitive {
            if let Some(tab) = self.tabs.get_mut(self.tab_active) {
                tab.private = true;
            }
        }
    }

    fn select_tool(&mut self, idx: usize) {
        self.mark_active_tab_private_if_sensitive();
        self.selected = Some(idx);
    }

    fn load_tab(&mut self, n: usize) {
        self.stash_tab();
        if let Some(tab) = self.tabs.get(n) {
            let tab = tab.clone();
            self.tab_active = n;
            self.selected = tab.tool;
            self.input = tab.input;
            self.param = tab.param;
            self.output = tab.output;
            if let Some(idx) = self.selected {
                self.active_cat = self.ops[idx].category.to_string();
            }
            self.view = View::Tools;
        }
    }

    fn run_selected(&mut self) {
        self.snapshot();
        if let Some(idx) = self.selected {
            let op = self.ops[idx];
            match (op.run)(&self.input, &self.param) {
                Ok(out) => {
                    if sensitive_tool_id(op.id) {
                        if let Some(tab) = self.tabs.get_mut(self.tab_active) {
                            tab.private = true;
                        }
                    }
                    let ts = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs() as i64)
                        .unwrap_or(0);
                    let private_tab = self
                        .tabs
                        .get(self.tab_active)
                        .is_some_and(|tab| tab.private);
                    if !private_tab {
                        self.history.insert(
                            0,
                            HistEntry {
                                ts,
                                tool: idx,
                                input: self.input.clone(),
                                param: self.param.clone(),
                                output: out.clone(),
                            },
                        );
                        self.history.truncate(50);
                    }
                    self.output = out;
                    self.status = format!("✓ {} done", op.name);
                    self.recents.retain(|id| id != op.id);
                    self.recents.insert(0, op.id.to_string());
                    self.recents.truncate(10);
                    self.settings_dirty = true;
                }
                Err(e) => {
                    self.status = format!("⚠ {e}");
                }
            }
        }
    }

    /// Guess what the input most likely is, and offer matching tools.
    /// Returns (kind label, op indices) for the strongest single guess.
    fn suggestions(&self) -> Option<(&'static str, Vec<usize>)> {
        let text = self.input.trim();
        if text.len() < 4 || text.len() > 200_000 {
            return None;
        }
        let find = |id: &str| self.ops.iter().position(|o| o.id == id);
        let pick = |ids: &[&str]| -> Vec<usize> { ids.iter().filter_map(|id| find(id)).collect() };
        // JWT: three dot-separated parts, header decodes to JSON with "alg".
        let parts: Vec<&str> = text.split('.').collect();
        if parts.len() == 3 && !text.contains(char::is_whitespace) {
            use base64::Engine;
            if let Ok(bytes) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(parts[0]) {
                if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                    if v.get("alg").is_some() {
                        return Some(("a JWT (login token)", pick(&["dev-jwt-decode"])));
                    }
                }
            }
        }
        // JSON document.
        if (text.starts_with('{') || text.starts_with('['))
            && serde_json::from_str::<serde_json::Value>(text).is_ok()
        {
            return Some((
                "JSON",
                pick(&[
                    "dev-json-pretty",
                    "dev-json-validate",
                    "dev-jsonpath",
                    "dev-json-to-ts",
                ]),
            ));
        }
        // Stack trace.
        let at_frames = text
            .lines()
            .filter(|l| l.trim_start().starts_with("at "))
            .count();
        if text.contains("Traceback (most recent call last)") || at_frames >= 2 {
            return Some(("a stack trace", pick(&["an-stack-clean", "an-log-analyze"])));
        }
        // UUID.
        let is_uuid = text.len() == 36
            && text.chars().enumerate().all(|(i, c)| match i {
                8 | 13 | 18 | 23 => c == '-',
                _ => c.is_ascii_hexdigit(),
            });
        if is_uuid {
            return Some(("a UUID", pick(&["dev-uuid-validate"])));
        }
        // Hash (hex of a known digest length).
        if [32usize, 40, 56, 64, 96, 128].contains(&text.len())
            && text.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(("a hash fingerprint", pick(&["dev-hash-identify"])));
        }
        // Web address.
        if (text.starts_with("http://") || text.starts_with("https://"))
            && !text.contains(char::is_whitespace)
        {
            return Some(("a web address", pick(&["dev-url-parse"])));
        }
        // Base64 that decodes to mostly readable text.
        if text.len() >= 20 && !text.contains(char::is_whitespace) {
            use base64::Engine;
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(text) {
                let printable = bytes
                    .iter()
                    .filter(|b| matches!(b, 9 | 10 | 13 | 32..=126))
                    .count();
                if !bytes.is_empty() && printable * 10 >= bytes.len() * 9 {
                    return Some(("Base64", pick(&["enc-base64-decode"])));
                }
            }
        }
        None
    }

    fn handle_drop(&mut self, path: &std::path::Path) {
        self.view = View::Tools;
        let is_pdf = path
            .extension()
            .map(|e| e.eq_ignore_ascii_case("pdf"))
            .unwrap_or(false);
        if is_pdf {
            self.input = path.display().to_string();
            if let Some(idx) = self.ops.iter().position(|o| o.id == "pdf-info") {
                self.select_tool(idx);
                self.active_cat = self.ops[idx].category.to_string();
                self.run_selected();
                self.status = format!("Dropped PDF: {}", path.display());
            }
            return;
        }
        match std::fs::read(path) {
            Ok(bytes) if bytes.len() <= 10_000_000 => {
                self.input = String::from_utf8_lossy(&bytes).into_owned();
                self.status = format!("Dropped file loaded: {}", path.display());
            }
            Ok(_) => {
                self.status = "That file is over 10 MB \u{2014} too big to load as text".into();
            }
            Err(e) => {
                self.status = format!("\u{26A0} Could not read the dropped file: {e}");
            }
        }
    }

    fn launcher_ui(&mut self, ctx: &egui::Context) {
        let q = self.launcher_query.trim().to_lowercase();
        let rows: Vec<(usize, String)> = self
            .ops
            .iter()
            .enumerate()
            .filter(|(_, op)| {
                q.is_empty()
                    || op.name.to_lowercase().contains(&q)
                    || op.id.contains(&q)
                    || op.category.to_lowercase().contains(&q)
            })
            .take(50)
            .map(|(i, op)| (i, format!("{}  \u{00B7}  {}", op.name, op.category)))
            .collect();
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) && !rows.is_empty() {
            self.launcher_sel = (self.launcher_sel + 1).min(rows.len() - 1);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
            self.launcher_sel = self.launcher_sel.saturating_sub(1);
        }
        let mut pick: Option<usize> = None;
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
            if let Some((idx, _)) = rows.get(self.launcher_sel) {
                pick = Some(*idx);
            }
        }
        let sel = self.launcher_sel;
        egui::Window::new("\u{2328} Quick launcher \u{2014} Ctrl+K")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, [0.0, 90.0])
            .show(ctx, |ui| {
                ui.set_min_width(520.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.launcher_query)
                        .desired_width(f32::INFINITY)
                        .hint_text("Start typing a tool name\u{2026} \u{2191}\u{2193} to move, Enter to open"),
                );
                if self.launcher_focus {
                    resp.request_focus();
                    self.launcher_focus = false;
                }
                if resp.changed() {
                    self.launcher_sel = 0;
                }
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        for (row, (idx, label)) in rows.iter().enumerate() {
                            if ui
                                .add_sized(
                                    [ui.available_width(), 24.0],
                                    egui::Button::new(label).selected(row == sel),
                                )
                                .clicked()
                            {
                                pick = Some(*idx);
                            }
                        }
                        if rows.is_empty() {
                            ui.label("No tool matches that.");
                        }
                    });
            });
        if let Some(idx) = pick {
            self.select_tool(idx);
            self.active_cat = self.ops[idx].category.to_string();
            self.view = View::Tools;
            self.param.clear();
            self.status.clear();
            close = true;
        }
        if close {
            self.launcher_open = false;
        }
    }

    fn run_pipeline(&mut self) {
        self.pipe_output = run_pipeline(self.pipe_input.clone(), &self.pipe_steps, run_op)
            .unwrap_or_else(|error| error);
    }

    fn pipelines_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Pipelines \u{2014} run tools one after another");
        ui.label("Each step's output becomes the next step's input.");
        ui.columns(2, |cols| {
            cols[0].label(egui::RichText::new("Input").strong());
            cols[0].add(
                egui::TextEdit::multiline(&mut self.pipe_input)
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );
            cols[1].label(egui::RichText::new("Output").strong());
            cols[1].add(
                egui::TextEdit::multiline(&mut self.pipe_output)
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );
        });
        ui.separator();
        ui.heading("Current chain");
        if self.pipe_steps.is_empty() {
            ui.label("No steps yet \u{2014} pick a tool on the Tools tab, then add it here.");
        }
        let mut remove: Option<usize> = None;
        for n in 0..self.pipe_steps.len() {
            let id = self.pipe_steps[n].0.clone();
            let name = self
                .ops
                .iter()
                .find(|o| o.id == id)
                .map(|o| o.name.to_string())
                .unwrap_or(id);
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{}. {}", n + 1, name));
                ui.add(
                    egui::TextEdit::singleline(&mut self.pipe_steps[n].1)
                        .desired_width(280.0)
                        .hint_text("parameter (optional)"),
                );
                if ui.button("\u{2715}").clicked() {
                    remove = Some(n);
                }
            });
        }
        if let Some(n) = remove {
            self.pipe_steps.remove(n);
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("\u{FF0B} Add the tool picked on the Tools tab")
                .clicked()
            {
                if let Some(idx) = self.selected {
                    let op = self.ops[idx];
                    self.pipe_steps
                        .push((op.id.to_string(), self.param.clone()));
                }
            }
            if ui.button("\u{25B6} Run chain").clicked() {
                self.run_pipeline();
            }
            if ui.button("Clear chain").clicked() {
                self.pipe_steps.clear();
            }
        });
        ui.separator();
        ui.heading("Saved chains");
        ui.horizontal_wrapped(|ui| {
            ui.label("Name:");
            ui.add(egui::TextEdit::singleline(&mut self.pipe_name).desired_width(240.0));
            if ui.button("Save chain").clicked() {
                let name = self.pipe_name.trim().to_string();
                if name.is_empty() {
                    self.pipe_output = "Give the chain a name first.".into();
                } else if self.pipe_steps.is_empty() {
                    self.pipe_output = "The chain is empty.".into();
                } else if let Some(existing) = self.saved_pipes.iter_mut().find(|(n, _)| *n == name)
                {
                    existing.1 = self.pipe_steps.clone();
                    self.settings_dirty = true;
                    self.pipe_output = format!("Updated chain \u{2018}{name}\u{2019}.");
                } else {
                    self.saved_pipes
                        .push((name.clone(), self.pipe_steps.clone()));
                    self.settings_dirty = true;
                    self.pipe_output = format!("Saved chain \u{2018}{name}\u{2019}.");
                }
            }
        });
        let mut load: Option<usize> = None;
        let mut delete: Option<usize> = None;
        for (n, (name, steps)) in self.saved_pipes.iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{name} ({} steps)", steps.len()));
                if ui.button("Load").clicked() {
                    load = Some(n);
                }
                if ui.button("Delete").clicked() {
                    delete = Some(n);
                }
            });
        }
        if let Some(n) = load {
            self.pipe_steps = self.saved_pipes[n].1.clone();
        }
        if let Some(n) = delete {
            self.saved_pipes.remove(n);
            self.settings_dirty = true;
        }
    }

    fn regex_lab_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Regex Lab \u{2014} live pattern tester");
        ui.horizontal_wrapped(|ui| {
            ui.label("Pattern:");
            ui.add(
                egui::TextEdit::singleline(&mut self.lab_pattern)
                    .desired_width(480.0)
                    .hint_text("e.g. \\b\\w+@\\w+\\.\\w+\\b"),
            );
            ui.checkbox(&mut self.lab_icase, "Case-insensitive");
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Saved:");
            let names: Vec<&str> = self.saved_regex.iter().map(|(n, _)| n.as_str()).collect();
            let mut sel = self.lab_sel.min(names.len().saturating_sub(1));
            egui::ComboBox::from_id_salt("lab_box")
                .selected_text(names.get(sel).copied().unwrap_or("\u{2014} none \u{2014}"))
                .show_ui(ui, |ui| {
                    for (i, n) in names.iter().enumerate() {
                        ui.selectable_value(&mut sel, i, *n);
                    }
                });
            self.lab_sel = sel;
            if ui.button("Load").clicked() {
                if let Some((_, pat)) = self.saved_regex.get(self.lab_sel) {
                    self.lab_pattern = pat.clone();
                }
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.lab_name)
                    .desired_width(130.0)
                    .hint_text("name for Save"),
            );
            if ui.button("Save pattern").clicked() {
                let name = if self.lab_name.trim().is_empty() {
                    format!("Pattern {}", self.saved_regex.len() + 1)
                } else {
                    self.lab_name.trim().to_string()
                };
                if let Some(existing) = self.saved_regex.iter_mut().find(|(n, _)| *n == name) {
                    existing.1 = self.lab_pattern.clone();
                } else {
                    self.saved_regex.push((name, self.lab_pattern.clone()));
                }
                self.settings_dirty = true;
            }
            if ui.button("Delete").clicked() && !self.saved_regex.is_empty() {
                let n = self.lab_sel.min(self.saved_regex.len() - 1);
                self.saved_regex.remove(n);
                self.lab_sel = 0;
                self.settings_dirty = true;
            }
        });
        ui.label(egui::RichText::new("Test text").strong());
        ui.add(
            egui::TextEdit::multiline(&mut self.lab_text)
                .desired_rows(8)
                .desired_width(f32::INFINITY),
        );
        if self.lab_pattern.trim().is_empty() {
            ui.label("Type a pattern above and the matches light up here as you type.");
            return;
        }
        match regex::RegexBuilder::new(&self.lab_pattern)
            .case_insensitive(self.lab_icase)
            .build()
        {
            Err(e) => {
                ui.label(
                    egui::RichText::new(format!("\u{26A0} {e}"))
                        .color(egui::Color32::from_rgb(229, 72, 77)),
                );
            }
            Ok(re) => {
                let text = self.lab_text.clone();
                let plain = egui::text::TextFormat {
                    font_id: egui::FontId::monospace(13.0),
                    ..Default::default()
                };
                let matched = egui::text::TextFormat {
                    font_id: egui::FontId::monospace(13.0),
                    background: egui::Color32::from_rgb(0x6b, 0x07, 0x00),
                    ..Default::default()
                };
                let mut job = egui::text::LayoutJob::default();
                let mut listing = String::new();
                let mut last = 0usize;
                let mut count = 0usize;
                for caps in re.captures_iter(&text) {
                    let m = caps.get(0).expect("group 0 always exists");
                    count += 1;
                    if m.start() > last {
                        job.append(&text[last..m.start()], 0.0, plain.clone());
                    }
                    job.append(m.as_str(), 0.0, matched.clone());
                    last = m.end().max(last);
                    listing.push_str(&format!(
                        "{}\u{2013}{}: {}\n",
                        m.start(),
                        m.end(),
                        m.as_str()
                    ));
                    for gi in 1..caps.len() {
                        if let Some(g) = caps.get(gi) {
                            listing.push_str(&format!("    group {gi}: {}\n", g.as_str()));
                        }
                    }
                }
                if last < text.len() {
                    job.append(&text[last..], 0.0, plain);
                }
                ui.label(egui::RichText::new(format!("{count} match(es)")).strong());
                if count > 0 {
                    egui::ScrollArea::vertical()
                        .max_height(150.0)
                        .id_salt("lab_highlight")
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(job).wrap());
                        });
                    ui.label(egui::RichText::new(listing).monospace());
                }
            }
        }
    }

    /// Batch run: apply the selected tool to every picked file's text and
    /// write one `<name>.out.txt` per file into a picked folder.
    #[cfg(windows)]
    fn batch_run(&mut self) {
        let Some(idx) = self.selected else {
            self.status = "Pick a tool first, then batch-run it".into();
            return;
        };
        let op = self.ops[idx];
        if op.category == "Files" {
            self.status =
                "Batch works with text tools \u{2014} the Files tools take paths, not contents"
                    .into();
            return;
        }
        let Some(files) = rfd::FileDialog::new().pick_files() else {
            return;
        };
        let Some(folder) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        self.snapshot();
        let mut summary = String::new();
        let (mut ok, mut failed) = (0usize, 0usize);
        for path in &files {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "file".into());
            let result = std::fs::read(path)
                .map_err(|e| e.to_string())
                .and_then(|bytes| {
                    if bytes.len() > 10_000_000 {
                        return Err("over 10 MB".into());
                    }
                    (op.run)(&String::from_utf8_lossy(&bytes), &self.param.clone())
                })
                .and_then(|out| {
                    let out_name = format!("{name}.out.txt");
                    std::fs::write(folder.join(&out_name), out)
                        .map_err(|e| e.to_string())
                        .map(|()| out_name)
                });
            match result {
                Ok(out_name) => {
                    ok += 1;
                    summary.push_str(&format!("\u{2713} {name} \u{2192} {out_name}\n"));
                }
                Err(e) => {
                    failed += 1;
                    summary.push_str(&format!("\u{2717} {name}: {e}\n"));
                }
            }
        }
        self.output = format!(
            "Batch run of {} on {} file(s): {ok} done, {failed} failed.\n\n{summary}",
            op.name,
            files.len()
        );
        self.status = format!("\u{2713} Batch done: {ok} ok, {failed} failed");
    }

    #[cfg(not(windows))]
    #[allow(dead_code)]
    fn batch_run(&mut self) {
        self.status = "Batch run is available in the Windows build".into();
    }

    /// Scan the replace folder and return hits plus an incomplete-scan flag.
    fn rep_scan(&self) -> Result<(RepHits, bool), String> {
        preview(
            std::path::Path::new(self.rep_folder.trim()),
            &self.rep_find,
            self.rep_regex,
            &self.rep_exts,
        )
    }

    fn replace_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Project find & replace");
        ui.label("Searches text files under a folder (skips links, .git, target, node_modules, and files over 2 MB; scans up to 5,000 files, 10,000 folders, and 100 MB total). Preview first \u{2014} Apply only writes the files the preview found, and first keeps each original beside it as a <name>.bak backup.");
        ui.horizontal_wrapped(|ui| {
            ui.label("Folder:");
            ui.add(
                egui::TextEdit::singleline(&mut self.rep_folder)
                    .desired_width(420.0)
                    .hint_text("e.g. C:\\code\\my-project"),
            );
            #[cfg(windows)]
            if ui.button("Browse\u{2026}").clicked() {
                if let Some(f) = rfd::FileDialog::new().pick_folder() {
                    self.rep_folder = f.display().to_string();
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Find:");
            ui.add(egui::TextEdit::singleline(&mut self.rep_find).desired_width(300.0));
            ui.label("Replace with:");
            ui.add(egui::TextEdit::singleline(&mut self.rep_replace).desired_width(300.0));
            ui.checkbox(&mut self.rep_regex, "Regex");
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("File extensions:");
            ui.add(
                egui::TextEdit::singleline(&mut self.rep_exts)
                    .desired_width(240.0)
                    .hint_text("rs, toml, md \u{2014} blank = all"),
            );
            if ui.button("\u{1F50D} Preview").clicked() {
                match self.rep_scan() {
                    Ok((hits, truncated)) => {
                        let total: usize = hits.iter().map(|h| h.1).sum();
                        self.rep_note = if truncated {
                            format!(
                                "{} match(es) in {} file(s). Safety limit reached; preview is incomplete.",
                                total,
                                hits.len()
                            )
                        } else {
                            format!("{} match(es) in {} file(s).", total, hits.len())
                        };
                        self.rep_hits = hits;
                        self.rep_key = format!(
                            "{}\u{1}{}\u{1}{}\u{1}{}",
                            self.rep_folder, self.rep_find, self.rep_replace, self.rep_regex
                        );
                    }
                    Err(e) => {
                        self.rep_hits.clear();
                        self.rep_note = e;
                    }
                }
            }
            let key_now = format!(
                "{}\u{1}{}\u{1}{}\u{1}{}",
                self.rep_folder, self.rep_find, self.rep_replace, self.rep_regex
            );
            let fresh = !self.rep_hits.is_empty() && key_now == self.rep_key;
            if ui
                .add_enabled(fresh, egui::Button::new("\u{2713} Apply to these files"))
                .clicked()
            {
                let re = if self.rep_regex {
                    regex::Regex::new(&self.rep_find).ok()
                } else {
                    None
                };
                let (mut files, mut edits, mut failures) = (0usize, 0usize, 0usize);
                for (path, _, _) in &self.rep_hits {
                    let Ok(text) = std::fs::read_to_string(path) else {
                        failures += 1;
                        continue;
                    };
                    match replace_text(&text, &self.rep_find, &self.rep_replace, re.as_ref()) {
                        Ok((new, count)) if new != text => {
                            if replace_write(path, &new) {
                                files += 1;
                                edits += count;
                            } else {
                                failures += 1;
                            }
                        }
                        Ok(_) => {}
                        Err(_) => failures += 1,
                    }
                }
                self.rep_note = format!("Applied: {edits} replacement(s) in {files} file(s).");
                if files > 0 {
                    self.rep_note.push_str(" Each original is kept beside it as a .bak file.");
                }
                if failures > 0 {
                    self.rep_note.push_str(&format!(" {failures} file(s) could not be replaced."));
                }
                self.rep_hits.clear();
            }
        });
        if !self.rep_note.is_empty() {
            ui.label(egui::RichText::new(&self.rep_note).strong());
        }
        ui.separator();
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (path, count, samples) in &self.rep_hits {
                ui.label(
                    egui::RichText::new(format!("{} \u{2014} {count} match(es)", path.display()))
                        .strong(),
                );
                for (ln, line) in samples {
                    ui.label(
                        egui::RichText::new(format!("  {ln}: {line}"))
                            .monospace()
                            .small(),
                    );
                }
            }
        });
    }

    fn json_tree_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("JSON Tree Explorer");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Load from Input (Tools tab)").clicked() {
                self.tree_text = self.input.clone();
                self.tree_path.clear();
            }
            if ui.button("Paste JSON here").clicked() {
                self.tree_text.clear();
                self.tree_path.clear();
            }
        });
        ui.add(
            egui::TextEdit::multiline(&mut self.tree_text)
                .desired_rows(6)
                .desired_width(f32::INFINITY)
                .hint_text("Paste JSON here, or load it from the Tools tab Input"),
        );
        if !self.tree_path.is_empty() {
            ui.label(format!("Copied path: {}", self.tree_path));
        }
        ui.separator();
        match serde_json::from_str::<serde_json::Value>(self.tree_text.trim()) {
            Ok(v) => {
                let mut clicked: Option<String> = None;
                egui::ScrollArea::vertical().show(ui, |ui| {
                    json_tree_node(ui, &v, "$", "$", &mut clicked);
                });
                if let Some(path) = clicked {
                    ui.ctx().copy_text(path.clone());
                    self.tree_path = path;
                }
            }
            Err(e) => {
                if !self.tree_text.trim().is_empty() {
                    ui.label(
                        egui::RichText::new(format!("\u{26A0} Not valid JSON: {e}"))
                            .color(egui::Color32::from_rgb(229, 72, 77)),
                    );
                } else {
                    ui.label("Nothing to show yet.");
                }
            }
        }
    }
}

impl App {
    fn tool_strip(&mut self, ui: &mut egui::Ui, menu_data: &[ToolCategory]) {
        // Only complete quick actions are admitted to the strip. The More
        // menu keeps every tool reachable, even with both rails open.
        let matched: Vec<(usize, &'static str)> = if self.search.trim().is_empty() {
            Vec::new()
        } else {
            self.filtered()
                .into_iter()
                .map(|i| (i, self.ops[i].name))
                .collect()
        };
        let (category, items): (&str, &[(usize, &'static str)]) = if self.search.trim().is_empty() {
            menu_data
                .iter()
                .find(|(c, _)| *c == self.active_cat)
                .map(|(c, items)| (*c, items.as_slice()))
                .unwrap_or(("Tools", &[]))
        } else {
            ("Search results", matched.as_slice())
        };
        let mut ribbon_pick = None;
        ui.horizontal(|ui| {
            let category_label = category.trim_start_matches(['★', '◷', ' ']);
            let reserved = btn_min_width(ui, "More tools…") + 8.0;
            let ordered = ui_layout::quick_tools(items, self.selected);
            let widths = ordered
                .iter()
                .map(|(_, name)| btn_min_width(ui, name))
                .collect::<Vec<_>>();
            let count = ui_layout::quick_count(
                ui.available_width(),
                &widths,
                8.0,
                reserved + btn_min_width(ui, category_label) + 8.0,
            );
            ui.label(egui::RichText::new(category_label).color(GREEN).strong());
            for (idx, name) in ordered.into_iter().take(count.min(5)) {
                if ui
                    .add(egui::Button::new(*name).selected(Some(*idx) == self.selected))
                    .on_hover_text(self.ops[*idx].description)
                    .clicked()
                {
                    ribbon_pick = Some(*idx);
                }
            }
            ui.menu_button("More tools…", |ui| {
                egui::ScrollArea::vertical()
                    .max_height(300.0)
                    .show(ui, |ui| {
                        for (idx, name) in items {
                            if ui
                                .selectable_label(Some(*idx) == self.selected, *name)
                                .clicked()
                            {
                                ribbon_pick = Some(*idx);
                                ui.close();
                            }
                        }
                        if items.is_empty() {
                            ui.label("No matching tools.");
                        }
                    });
            });
            if items.is_empty() {
                ui.label(egui::RichText::new("No matching tools").color(MUTED));
            }
        });
        if let Some(idx) = ribbon_pick {
            self.select_tool(idx);
            if !self.search.trim().is_empty() {
                self.active_cat = self.ops[idx].category.to_string();
            }
            self.param.clear();
            self.status.clear();
        }
    }

    fn work_tabs(&mut self, ui: &mut egui::Ui) {
        // Work tabs: several jobs side by side, each with its own state.
        // The row scrolls sideways, so many tabs never get cut off.
        let mut tab_action: Option<(usize, char)> = None;
        ui.horizontal(|ui| {
            let tab_width = (ui.available_width()
                - btn_min_width(ui, "+ New tab")
                - btn_min_width(ui, "Snippets…")
                - 22.0)
                .max(80.0);
            egui::ScrollArea::horizontal()
                .max_width(tab_width)
                .id_salt("worktabs")
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for (n, tab) in self.tabs.iter().enumerate() {
                            let name = tab
                                .tool
                                .and_then(|i| self.ops.get(i))
                                .map(|o| o.name)
                                .unwrap_or("New tab");
                            let switch = ui
                                .add(egui::Button::new(name).selected(n == self.tab_active))
                                .on_hover_text(
                                    "Switch work tab. Each tab keeps its own tool and text.",
                                );
                            if switch.clicked() {
                                tab_action = Some((n, 's'));
                            }
                            let close_label = format!("Close {name}");
                            let close = ui.small_button("×").on_hover_text(&close_label);
                            close.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    true,
                                    &close_label,
                                )
                            });
                            if close.clicked() {
                                tab_action = Some((n, 'x'));
                            }
                        }
                    });
                });
            if ui
                .button("+ New tab")
                .on_hover_text("Open a new work tab")
                .clicked()
            {
                tab_action = Some((usize::MAX, 'n'));
            }
            self.snippets_menu(ui);
        });
        match tab_action {
            Some((_, 'n')) => {
                self.stash_tab();
                self.tabs.push(WorkTab {
                    tool: self.selected,
                    ..Default::default()
                });
                let n = self.tabs.len() - 1;
                self.load_tab(n);
            }
            Some((n, 'x')) => {
                if self.tabs.len() > 1 {
                    self.tabs.remove(n);
                    let next = self.tab_active.min(self.tabs.len() - 1);
                    self.tab_active = usize::MAX;
                    self.load_tab(next);
                } else {
                    self.tabs[0] = WorkTab {
                        tool: self.selected,
                        ..Default::default()
                    };
                    self.input.clear();
                    self.param.clear();
                    self.output.clear();
                }
            }
            Some((n, 's')) => {
                self.search.clear();
                self.load_tab(n);
            }
            _ => {}
        }
    }

    fn snippets_menu(&mut self, ui: &mut egui::Ui) {
        // Snippet library: reusable inputs, saved between sessions.
        ui.menu_button("Snippets…", |ui| {
            let names: Vec<&str> = self.snippets.iter().map(|(n, _)| n.as_str()).collect();
            let mut sel = self.snip_sel.min(names.len().saturating_sub(1));
            egui::ComboBox::from_id_salt("snip_box")
                .selected_text(names.get(sel).copied().unwrap_or("\u{2014} none \u{2014}"))
                .show_ui(ui, |ui| {
                    for (i, n) in names.iter().enumerate() {
                        ui.selectable_value(&mut sel, i, *n);
                    }
                });
            self.snip_sel = sel;
            if ui.button("Insert").clicked() {
                if let Some((_, txt)) = self.snippets.get(self.snip_sel) {
                    let txt = txt.clone();
                    self.snapshot();
                    self.input = txt;
                }
            }
            ui.label("Snippet name");
            ui.add(
                egui::TextEdit::singleline(&mut self.snip_name)
                    .desired_width(200.0)
                    .hint_text("name for Save"),
            );
            if ui.button("Save input").clicked() {
                let name = if self.snip_name.trim().is_empty() {
                    format!("Snippet {}", self.snippets.len() + 1)
                } else {
                    self.snip_name.trim().to_string()
                };
                if let Some(existing) = self.snippets.iter_mut().find(|(n, _)| *n == name) {
                    existing.1 = self.input.clone();
                } else {
                    self.snippets.push((name, self.input.clone()));
                }
                self.settings_dirty = true;
                self.status = "Snippet saved".into();
            }
            if ui.button("Delete").clicked() && !self.snippets.is_empty() {
                let n = self.snip_sel.min(self.snippets.len() - 1);
                self.snippets.remove(n);
                self.snip_sel = 0;
                self.settings_dirty = true;
            }
        });
    }

    fn tools_ui(&mut self, ui: &mut egui::Ui, menu_data: &[ToolCategory], workbench_height: f32) {
        let start_y = ui.cursor().top();
        self.tool_strip(ui, menu_data);
        ui.separator();
        self.work_tabs(ui);
        ui.separator();
        let Some(idx) = self.selected else {
            ui.label("Choose a tool in Tool browser or search with Ctrl+K.");
            return;
        };
        let op = self.ops[idx];
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(op.name).strong().size(20.0).color(TEXT))
                .on_hover_text(format!("[{}]  id: {}", op.category, op.id));
            let is_fav = self.favorites.iter().any(|id| id == op.id);
            let star = if is_fav {
                "Remove favorite"
            } else {
                "Add favorite"
            };
            if ui
                .button(star)
                .on_hover_text("Add or remove this tool from the \u{2605} Favorites category.")
                .clicked()
            {
                if is_fav {
                    self.favorites.retain(|id| id != op.id);
                } else {
                    self.favorites.push(op.id.to_string());
                }
                self.settings_dirty = true;
            }
        });

        ui.label(op.description);
        ui.add_space(3.0);
        // Smart paste: if the input looks like a known kind of data,
        // offer the matching tools as one-click chips.
        if let Some((kind, idxs)) = self.suggestions() {
            let mut jump: Option<usize> = None;
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(format!("Looks like {kind}:"))
                        .strong()
                        .color(GREEN),
                );
                for i in idxs {
                    if ui.button(self.ops[i].name).clicked() {
                        jump = Some(i);
                    }
                }
            });
            if let Some(i) = jump {
                self.select_tool(i);
                self.active_cat = self.ops[i].category.to_string();
                self.param.clear();
                self.run_selected();
            }
        }
        if let Some(hint) = self.selected.and_then(|i| self.ops[i].param_hint) {
            ui.label(egui::RichText::new("Parameter").strong());
            ui.add(
                egui::TextEdit::singleline(&mut self.param)
                    .id(egui::Id::new("workbench-parameter"))
                    .desired_width(f32::INFINITY)
                    .hint_text(hint),
            );
            ui.label(
                egui::RichText::new(format!(
                    "Format: {hint} — separate multiple values with |||"
                ))
                .small()
                .color(MUTED),
            );
        }
        ui.add_space(4.0);
        if ui_layout::dual_editors(ui.available_width()) {
            let height = ui_layout::editor_height(workbench_height - (ui.cursor().top() - start_y));
            ui.columns(2, |cols| {
                Self::editor(
                    &mut cols[0],
                    "Input",
                    &mut self.input,
                    "workbench-input",
                    height,
                );
                Self::editor(
                    &mut cols[1],
                    "Output",
                    &mut self.output,
                    "workbench-output",
                    height,
                );
            });
        } else {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.compact_output, false, "Input");
                ui.selectable_value(&mut self.compact_output, true, "Output");
            });
            let height = ui_layout::editor_height(workbench_height - (ui.cursor().top() - start_y));
            if self.compact_output {
                Self::editor(ui, "Output", &mut self.output, "workbench-output", height);
            } else {
                Self::editor(ui, "Input", &mut self.input, "workbench-input", height);
            }
        }
    }
}

/// Match the modifiers at each key press, not the final state of this frame.
/// Taking both shortcuts once before launcher/widgets prevents an accepted
/// Ctrl+Enter from also selecting a launcher row or being used by a text editor.
fn take_workbench_shortcuts(ctx: &egui::Context) -> (bool, bool) {
    let mut launcher = false;
    let mut run = false;
    ctx.input_mut(|input| {
        input.events.retain(|event| {
            let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            match key {
                egui::Key::K if modifiers.command || modifiers.ctrl => {
                    launcher = true;
                    false
                }
                egui::Key::Enter if modifiers.ctrl => {
                    run = true;
                    false
                }
                _ => true,
            }
        });
    });
    (launcher, run)
}

impl eframe::App for App {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Final save on a clean close: settings + the work
        // session, so the next launch reopens exactly here. (The
        // session is also autosaved while working — see update —
        // so a crash loses at most the last moments of typing.)
        self.stash_tab();
        self.save_session();
        self.save_settings();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.stash_tab();
        if !self.startup_geometry_checked {
            let (inner, outer, monitor, maximized, scale) = ctx.input(|i| {
                let v = i.viewport();
                (
                    v.inner_rect,
                    v.outer_rect,
                    v.monitor_size,
                    v.maximized,
                    i.pixels_per_point,
                )
            });
            if maximized == Some(true) {
                self.startup_geometry_checked = true;
            } else if let (Some(inner), Some(outer), Some(monitor)) = (inner, outer, monitor) {
                // Ignore transient empty startup surfaces. The real native frame
                // and monitor must be known before changing the saved position.
                if inner.is_positive() && outer.is_positive() {
                    let current = inner.size();
                    let placement = ui_layout::startup_work_area(outer, scale).and_then(|work| {
                        ui_layout::startup_placement(outer, current, work, 1.0 / scale)
                    });
                    if let Some((position, client)) = placement {
                        if current != client {
                            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(client));
                        }
                        if outer.min != position {
                            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(position));
                        }
                    } else {
                        // No native work area available: retain the conservative
                        // previous size adjustment, with no guessed monitor origin.
                        let adjusted = ui_layout::startup_client(
                            [current.x, current.y],
                            [monitor.x, monitor.y],
                        );
                        if [current.x, current.y] != adjusted {
                            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                                adjusted[0],
                                adjusted[1],
                            )));
                        }
                    }
                    self.startup_geometry_checked = true;
                }
            }
        }
        // Window geometry: remember where the window is so the
        // next launch opens in the same place (persisted via the
        // settings file's `win` line; only real changes save).
        if let (Some(outer), Some(inner)) = ctx.input(|i| {
            let v = i.viewport();
            (v.outer_rect, v.inner_rect)
        }) {
            let g = [outer.left(), outer.top(), inner.width(), inner.height()];
            if valid_window_geom(g) {
                let changed = match self.window_geom {
                    Some(old) => old.iter().zip(g.iter()).any(|(a, b)| (a - b).abs() > 1.0),
                    None => true,
                };
                if changed {
                    self.window_geom = Some(g);
                    self.settings_dirty = true;
                }
            }
        }
        // Work-session autosave (crash recovery): when the tabs
        // or view changed and a moment has passed since the last
        // save, write the session out atomically.
        let fp = self.session_fingerprint();
        if fp != self.session_hash
            && self.session_last_save.elapsed() >= Duration::from_millis(1500)
        {
            self.session_hash = fp;
            self.session_last_save = Instant::now();
            self.save_session();
        }
        // Route each shortcut's pressed event once before the launcher and
        // editors can act on the same Enter or K event.
        let (launcher_shortcut, run_shortcut) = take_workbench_shortcuts(ctx);
        // Ctrl+K / Cmd+K quick launcher.
        if launcher_shortcut {
            self.launcher_open = !self.launcher_open;
            if self.launcher_open {
                self.launcher_query.clear();
                self.launcher_sel = 0;
                self.launcher_focus = true;
            }
        }
        // Drag & drop: a dropped PDF shows its info; any other file loads as text.
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if let Some(path) = dropped.into_iter().next() {
            self.handle_drop(&path);
        }
        if self.launcher_open {
            self.launcher_ui(ctx);
        }
        // Auto-run on paste (opt-in): a paste into the window runs the
        // currently selected tool once the pasted text has landed.
        if self.paste_autorun
            && self.view == View::Tools
            && ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))))
        {
            self.autorun_pending = true;
        }
        // ===== Upper panel: title, tabs + search, category dropdowns =====
        // Snapshot of the menu structure (owned data, so the menu closures
        // never fight the borrow checker).
        let mut menu_data: Vec<ToolCategory> = Vec::new();
        for (idx, op) in self.ops.iter().enumerate() {
            match menu_data.iter_mut().find(|(c, _)| *c == op.category) {
                Some((_, items)) => items.push((idx, op.name)),
                None => menu_data.push((op.category, vec![(idx, op.name)])),
            }
        }
        // Synthetic categories first: ★ Favorites, then ◷ Recent.
        let resolve = |ids: &[String]| -> Vec<(usize, &'static str)> {
            ids.iter()
                .filter_map(|id| {
                    self.ops
                        .iter()
                        .position(|o| o.id == id)
                        .map(|i| (i, self.ops[i].name))
                })
                .collect()
        };
        let fav_items = resolve(&self.favorites);
        let recent_items = resolve(&self.recents);
        if !recent_items.is_empty() {
            menu_data.insert(0, ("\u{25F7} Recent", recent_items));
        }
        if !fav_items.is_empty() {
            menu_data.insert(0, ("\u{2605} Favorites", fav_items));
        }
        let compact = ui_layout::compact_chrome(ctx.content_rect().width());
        egui::TopBottomPanel::top("header")
            .frame(
                egui::Frame::new()
                    .fill(SURFACE)
                    .inner_margin(egui::Margin::same(10)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("DevTextTools").size(20.0).strong());
                    ui.label(
                        egui::RichText::new("OFFLINE")
                            .size(12.0)
                            .color(GREEN)
                            .strong(),
                    )
                    .on_hover_text(format!(
                        "{} tools. No network, cloud or ads.",
                        self.ops.len()
                    ));
                    let nav_open = if compact {
                        &mut self.compact_navigation_open
                    } else {
                        &mut self.navigation_open
                    };
                    if ui
                        .add(egui::Button::new("Tool browser").selected(*nav_open))
                        .clicked()
                    {
                        *nav_open = !*nav_open;
                        if compact && *nav_open {
                            self.show_history = false;
                        }
                    }
                    let history_label = format!("History ({})", self.history.len());
                    let search_label = "Search tools…   Ctrl+K";
                    let search_width = (ui.available_width()
                        - btn_min_width(ui, &history_label)
                        - btn_min_width(ui, "Clear")
                        - 16.0)
                        .max(140.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.search)
                            .id(egui::Id::new("global-tool-search"))
                            .desired_width(search_width)
                            .hint_text(search_label),
                    );
                    if resp.changed() {
                        if let Some(first) = self.filtered().first() {
                            self.select_tool(*first);
                            self.active_cat = self.ops[*first].category.to_string();
                            self.view = View::Tools;
                        }
                    }
                    if !self.search.is_empty()
                        && ui
                            .button("Clear")
                            .on_hover_text("Clear tool search")
                            .clicked()
                    {
                        self.search.clear();
                    }
                    if ui
                        .add(egui::Button::new(history_label).selected(self.show_history))
                        .on_hover_text("Show or hide local run history")
                        .clicked()
                    {
                        self.show_history = !self.show_history || self.view != View::Tools;
                        if self.show_history {
                            self.view = View::Tools;
                        }
                        if compact && self.show_history {
                            self.compact_navigation_open = false;
                        }
                    }
                });
            });

        let show_nav = ui_layout::browser_visible(
            compact,
            self.navigation_open,
            self.compact_navigation_open,
            self.show_history,
        );
        if show_nav {
            egui::SidePanel::left("tool-browser")
                .resizable(false)
                .exact_width(ui_layout::NAV_WIDTH)
                .frame(
                    egui::Frame::new()
                        .fill(RAIL)
                        .inner_margin(egui::Margin::same(10)),
                )
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("tool-browser-scroll")
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new("TOOL CATEGORIES")
                                    .color(MUTED)
                                    .small()
                                    .strong(),
                            );
                            ui.spacing_mut().item_spacing.y = 2.0;
                            let mut chosen = None;
                            for (cat, items) in &menu_data {
                                let active = self.view == View::Tools && self.active_cat == *cat;
                                let label = if cat.contains("Favorites") {
                                    "Favorites"
                                } else if cat.contains("Recent") {
                                    "Recent"
                                } else {
                                    cat
                                };
                                if ui
                                    .add_sized(
                                        [ui.available_width(), 29.0],
                                        egui::Button::new(label).selected(active),
                                    )
                                    .clicked()
                                {
                                    chosen = Some((*cat, items.first().map(|i| i.0)));
                                }
                            }
                            if let Some((cat, first)) = chosen {
                                self.search.clear();
                                self.active_cat = cat.to_string();
                                self.view = View::Tools;
                                let in_cat = self
                                    .selected
                                    .map(|s| self.ops[s].category == self.active_cat)
                                    .unwrap_or(false);
                                if !in_cat {
                                    if let Some(i) = first {
                                        self.select_tool(i);
                                        self.param.clear();
                                        self.status.clear();
                                    }
                                }
                                if compact {
                                    self.compact_navigation_open = false;
                                }
                            }
                            ui.separator();
                            ui.label(
                                egui::RichText::new("WORKSPACES")
                                    .color(MUTED)
                                    .small()
                                    .strong(),
                            );
                            for (view, label) in [
                                (View::Tools, "Tools"),
                                (View::Timers, "Timers"),
                                (View::Pipelines, "Pipelines"),
                                (View::RegexLab, "Regex Lab"),
                                (View::Replace, "Replace"),
                                (View::JsonTree, "JSON Tree"),
                            ] {
                                if ui
                                    .add_sized(
                                        [ui.available_width(), 29.0],
                                        egui::Button::new(label).selected(self.view == view),
                                    )
                                    .clicked()
                                {
                                    self.view = view;
                                    if compact {
                                        self.compact_navigation_open = false;
                                    }
                                }
                            }
                        });
                });
        }

        if self.settings_dirty {
            self.save_settings();
            self.settings_dirty = false;
        }
        if self.view == View::Timers {
            egui::CentralPanel::default().show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("timers_ui-scroll")
                    .show(ui, |ui| self.timers_ui(ui));
            });
            return;
        }
        if self.view == View::Pipelines {
            egui::CentralPanel::default().show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("pipelines_ui-scroll")
                    .show(ui, |ui| self.pipelines_ui(ui));
            });
            return;
        }
        if self.view == View::RegexLab {
            egui::CentralPanel::default().show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("regex_lab_ui-scroll")
                    .show(ui, |ui| self.regex_lab_ui(ui));
            });
            return;
        }
        if self.view == View::Replace {
            egui::CentralPanel::default().show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("replace_ui-scroll")
                    .show(ui, |ui| self.replace_ui(ui));
            });
            return;
        }
        if self.view == View::JsonTree {
            egui::CentralPanel::default().show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("json_tree_ui-scroll")
                    .show(ui, |ui| self.json_tree_ui(ui));
            });
            return;
        }

        if self.show_history {
            egui::SidePanel::right("history")
                .resizable(false)
                .exact_width(ui_layout::HISTORY_WIDTH)
                .frame(
                    egui::Frame::new()
                        .fill(RAIL)
                        .inner_margin(egui::Margin::same(10)),
                )
                .show(ctx, |ui| {
                    self.history_ui(ui);
                });
        }

        egui::TopBottomPanel::bottom("commands")
            .frame(
                egui::Frame::new()
                    .fill(SURFACE)
                    .inner_margin(egui::Margin::same(10)),
            )
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new("Run  Ctrl+Enter")
                                    .color(egui::Color32::BLACK)
                                    .strong(),
                            )
                            .fill(GREEN),
                        )
                        .on_hover_text("Run the selected tool")
                        .clicked()
                    {
                        self.run_selected();
                    }
                    if ui.button("Copy output").clicked() {
                        ui.ctx().copy_text(self.output.clone());
                        self.status = "Output copied".into();
                    }
                    if ui
                        .button("Output → Input")
                        .on_hover_text("Use output as input to another tool")
                        .clicked()
                    {
                        self.snapshot();
                        self.input = self.output.clone();
                        self.output.clear();
                    }
                    if ui.button("Undo").clicked() {
                        self.undo();
                    }
                    if ui.button("Redo").clicked() {
                        self.redo();
                    }
                    if ui
                        .button(egui::RichText::new("Clear").color(REDT))
                        .on_hover_text("Clear input, parameter and output. Undo can restore them.")
                        .clicked()
                    {
                        self.snapshot();
                        self.input.clear();
                        self.output.clear();
                        self.param.clear();
                        self.status.clear();
                    }
                    self.file_buttons(ui);
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .checkbox(&mut self.paste_autorun, "Auto-run on paste")
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    if self.status.is_empty() {
                        ui.label(egui::RichText::new("Ready · local workspace").color(MUTED));
                    } else {
                        let error = self.status.starts_with('?') || self.status.starts_with('⚠');
                        ui.add(
                            egui::Label::new(egui::RichText::new(&self.status).color(if error {
                                REDT
                            } else {
                                GREEN
                            }))
                            .truncate(),
                        )
                        .on_hover_text(&self.status);
                    }
                });
            });

        // The workbench scrolls only when the header or parameter controls
        // need extra room. Editors retain their own bounded scroll areas.
        egui::CentralPanel::default().show(ctx, |ui| {
            let workbench_height = ui.available_height();
            egui::ScrollArea::vertical()
                .id_salt("workbench-scroll")
                .max_height(workbench_height)
                .auto_shrink([false, false])
                .show(ui, |ui| self.tools_ui(ui, &menu_data, workbench_height));
        });

        if self.autorun_pending {
            self.autorun_pending = false;
            if self.selected.is_some() {
                self.run_selected();
            }
        }
        if run_shortcut {
            self.run_selected();
        }
    }
}

/// Render one JSON value as a fold-out tree; clicking "copy path" on a
/// scalar reports its JSONPath through `clicked`.
fn json_tree_node(
    ui: &mut egui::Ui,
    v: &serde_json::Value,
    label: &str,
    path: &str,
    clicked: &mut Option<String>,
) {
    use serde_json::Value;
    match v {
        Value::Object(map) => {
            egui::CollapsingHeader::new(format!("{label}  {{{}}}", map.len()))
                .id_salt(path)
                .show(ui, |ui| {
                    for (k, val) in map {
                        let child = if k.chars().all(|c| c.is_alphanumeric() || c == '_') {
                            format!("{path}.{k}")
                        } else {
                            format!("{path}[\"{k}\"]")
                        };
                        json_tree_node(ui, val, k, &child, clicked);
                    }
                });
        }
        Value::Array(items) => {
            egui::CollapsingHeader::new(format!("{label}  [{}]", items.len()))
                .id_salt(path)
                .show(ui, |ui| {
                    for (i, val) in items.iter().enumerate() {
                        let child = format!("{path}[{i}]");
                        json_tree_node(ui, val, &format!("[{i}]"), &child, clicked);
                    }
                });
        }
        _ => {
            ui.horizontal(|ui| {
                let val = match v {
                    Value::String(s) => format!("\"{s}\""),
                    Value::Null => "null".to_string(),
                    other => other.to_string(),
                };
                ui.label(egui::RichText::new(format!("{label}:")).weak());
                ui.label(egui::RichText::new(val).monospace());
                if ui.small_button("copy path").clicked() {
                    *clicked = Some(path.to_string());
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn cached_font_bytes_retries_failure_and_reuses_success() {
        static CACHE: OnceLock<Vec<u8>> = OnceLock::new();

        assert!(cached_font_bytes(&CACHE, || None).is_none());
        let first = cached_font_bytes(&CACHE, || Some(vec![1, 2, 3]))
            .expect("synthetic bytes available on retry");
        let again = cached_font_bytes(&CACHE, || panic!("successful cache must not reload"))
            .expect("cached synthetic bytes");
        assert_eq!(first, &[1, 2, 3]);
        assert!(std::ptr::eq(first, again));

        let shared = egui::FontData::from_static(first);
        let original = egui::FontData::from_owned(first.to_vec());
        assert_eq!(shared, original);
        assert!(matches!(&shared.font, std::borrow::Cow::Borrowed(_)));
        assert!(std::ptr::eq(first, shared.font.as_ref()));
    }

    fn shortcut_key(key: egui::Key, modifiers: egui::Modifiers, pressed: bool) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn shortcuts_match_press_modifiers_even_when_frame_modifiers_change() {
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..egui::Modifiers::NONE
        };
        let cmd = egui::Modifiers {
            command: true,
            mac_cmd: true,
            ..egui::Modifiers::NONE
        };
        for (key, command_only_accepted, expected) in [
            (egui::Key::K, true, (true, false)),
            (egui::Key::Enter, false, (false, true)),
        ] {
            let cases = [
                (ctrl, vec![shortcut_key(key, ctrl, true)], expected),
                (
                    egui::Modifiers::NONE,
                    vec![
                        shortcut_key(key, ctrl, true),
                        shortcut_key(key, egui::Modifiers::NONE, false),
                    ],
                    expected,
                ),
                (
                    ctrl,
                    vec![shortcut_key(key, egui::Modifiers::NONE, true)],
                    (false, false),
                ),
                (
                    egui::Modifiers::NONE,
                    vec![shortcut_key(key, egui::Modifiers::NONE, true)],
                    (false, false),
                ),
                (ctrl, vec![shortcut_key(key, ctrl, false)], (false, false)),
                (
                    ctrl,
                    vec![shortcut_key(key, ctrl, true), shortcut_key(key, ctrl, true)],
                    expected,
                ),
                (
                    ctrl,
                    vec![shortcut_key(egui::Key::F1, ctrl, true)],
                    (false, false),
                ),
                (
                    cmd,
                    vec![shortcut_key(key, cmd, true)],
                    if command_only_accepted {
                        expected
                    } else {
                        (false, false)
                    },
                ),
            ];
            for (modifiers, events, expected) in cases {
                let ctx = egui::Context::default();
                let _ = ctx.run(
                    egui::RawInput {
                        modifiers,
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        assert_eq!(take_workbench_shortcuts(ctx), expected, "{key:?}");
                        assert_eq!(take_workbench_shortcuts(ctx), (false, false));
                    },
                );
            }
        }
    }

    #[test]
    fn shortcut_dispatch_takes_only_matching_presses_before_launcher_input() {
        let ctrl = egui::Modifiers::CTRL;
        let plain = egui::Modifiers::NONE;
        let ctx = egui::Context::default();
        let _ = ctx.run(
            egui::RawInput {
                events: vec![
                    shortcut_key(egui::Key::K, ctrl, true),
                    shortcut_key(egui::Key::Enter, ctrl, true),
                    shortcut_key(egui::Key::Enter, plain, true),
                    shortcut_key(egui::Key::K, plain, false),
                ],
                ..Default::default()
            },
            |ctx| {
                assert_eq!(take_workbench_shortcuts(ctx), (true, true));
                assert_eq!(take_workbench_shortcuts(ctx), (false, false));
                // A normal Enter remains for launcher selection. The accepted
                // Ctrl+Enter no longer appears as an additional selection.
                assert_eq!(ctx.input(|i| i.num_presses(egui::Key::Enter)), 1);
                assert!(!ctx.input(|i| i.key_pressed(egui::Key::K)));
                assert!(ctx.input(|i| i.key_released(egui::Key::K)));
            },
        );
    }

    #[test]
    fn workbench_palette_survives_native_system_theme_changes() {
        let ctx = egui::Context::default();
        configure_style(&ctx);
        for system_theme in [egui::Theme::Light, egui::Theme::Dark, egui::Theme::Light] {
            let _ = ctx.run(
                egui::RawInput {
                    system_theme: Some(system_theme),
                    ..Default::default()
                },
                |ctx| {
                    assert_eq!(ctx.theme(), egui::Theme::Dark);
                    let style = ctx.style();
                    assert!(style.visuals.dark_mode);
                    assert_eq!(style.visuals.panel_fill, egui::Color32::BLACK);
                    assert_eq!(style.visuals.override_text_color, Some(TEXT));
                    assert_eq!(style.visuals.widgets.inactive.weak_bg_fill, CONTROL);
                    assert_eq!(style.visuals.selection.bg_fill, GREEN_DIM);
                    assert_eq!(style.visuals.selection.stroke.color, FOCUS);
                    assert_eq!(style.text_styles[&egui::TextStyle::Button].size, 14.0);
                    assert_eq!(style.text_styles[&egui::TextStyle::Monospace].size, 14.0);
                    assert_eq!(style.spacing.interact_size.y, 29.0);
                },
            );
        }
    }
    #[test]
    fn settings_v0_without_schema_line_loads_and_reports_v0() {
        // The pre-v0.8.0 format: no schema_version line at all.
        let ops = all_ops();
        let id = ops[0].id;
        let text = format!("fav\t{id}\nrecent\t{id}\nautorun\t1\n");
        let st = parse_settings(&text, &ops);
        assert_eq!(st.schema_version, 0);
        assert!(!st.future_schema);
        assert_eq!(st.favorites, vec![id.to_string()]);
        assert_eq!(st.recents, vec![id.to_string()]);
        assert!(st.autorun);
    }

    #[test]
    fn settings_v1_loads_with_window_geometry() {
        let ops = all_ops();
        let id = ops[0].id;
        let text = format!("schema_version\t1\nfav\t{id}\nwin\t100\t200\t1180\t760\n");
        let st = parse_settings(&text, &ops);
        assert_eq!(st.schema_version, 1);
        assert!(!st.future_schema);
        assert_eq!(st.favorites, vec![id.to_string()]);
        assert_eq!(st.window, Some([100.0, 200.0, 1180.0, 760.0]));
    }

    #[test]
    fn sensitive_history_is_discarded_and_scheduled_for_cleanup() {
        let ops = all_ops();
        let text = "schema_version\t1\nhist\t1\tgen-password-strength\tknown-password\t\tFair\n";
        let st = parse_settings(text, &ops);
        assert!(st.history.is_empty());
        assert!(st.purged_sensitive_history);
    }

    #[test]
    fn settings_from_a_newer_version_load_defaults_and_are_flagged() {
        // A file written by a future DevTextTools must load as
        // defaults with the future flag set (the GUI warns and
        // save_settings refuses to overwrite it) — never a
        // half-parse, never a silent wipe.
        let ops = all_ops();
        let id = ops[0].id;
        let text = format!("schema_version\t99\nfav\t{id}\n");
        let st = parse_settings(&text, &ops);
        assert_eq!(st.schema_version, 99);
        assert!(st.future_schema);
        assert!(st.favorites.is_empty());
    }

    #[test]
    fn window_geometry_is_range_checked() {
        let ops = all_ops();
        // Off-screen / nonsense rectangles are rejected.
        let st = parse_settings("win\t-99999\t0\t10\t10\n", &ops);
        assert_eq!(st.window, None);
        let st = parse_settings("win\t0\t0\t99999\t760\n", &ops);
        assert_eq!(st.window, None);
        let st = parse_settings("win\tleft\ttop\twide\ttall\n", &ops);
        assert_eq!(st.window, None);
    }

    #[test]
    fn session_round_trip_restores_tabs_active_and_view() {
        let ops = all_ops();
        let tabs = vec![
            WorkTab {
                tool: Some(0),
                input: "tabs\tand\nnewlines".into(),
                param: "p".into(),
                output: "o".into(),
                private: false,
            },
            WorkTab {
                tool: None,
                input: String::new(),
                param: String::new(),
                output: "second".into(),
                private: false,
            },
        ];
        let text = serialize_session(&tabs, 1, View::RegexLab, &ops);
        let (tabs2, active, view) = parse_session(&text, &ops).expect("session parses");
        assert_eq!(active, 1);
        assert_eq!(view, View::RegexLab);
        assert_eq!(tabs2.len(), 2);
        assert_eq!(tabs2[0].tool, Some(0));
        assert_eq!(tabs2[0].input, "tabs\tand\nnewlines");
        assert_eq!(tabs2[1].tool, None);
        assert_eq!(tabs2[1].output, "second");
    }

    #[test]
    fn sensitive_session_data_is_never_serialized_or_restored() {
        let ops = all_ops();
        let tool = ops
            .iter()
            .position(|op| op.id == "gen-password-strength")
            .expect("password checker is registered");
        let tabs = vec![WorkTab {
            tool: Some(tool),
            input: "known-password".into(),
            param: "secret-parameter".into(),
            output: "strength result".into(),
            ..Default::default()
        }];
        let text = serialize_session(&tabs, 0, View::Tools, &ops);
        assert!(!text.contains("known-password"));
        assert!(!text.contains("secret-parameter"));
        assert!(!text.contains("strength result"));

        let (restored, _, _) = parse_session(
            "schema_version\t1\ntab\tgen-password-strength\tknown-password\tsecret-parameter\tstrength result\n",
            &ops,
        )
        .expect("legacy sensitive session parses");
        assert!(restored[0].private);
        assert!(restored[0].input.is_empty());
        assert!(restored[0].param.is_empty());
        assert!(restored[0].output.is_empty());
    }

    #[test]
    fn session_garbage_or_future_format_starts_fresh() {
        let ops = all_ops();
        assert!(parse_session("", &ops).is_none());
        assert!(parse_session("not a session at all", &ops).is_none());
        assert!(parse_session("schema_version\t99\ntab\t-\ta\tb\tc\n", &ops).is_none());
        // An out-of-range active index is clamped, not fatal.
        let tabs = vec![WorkTab::default()];
        let text = serialize_session(&tabs, 0, View::Tools, &ops).replace("active\t0", "active\t9");
        let (_, active, _) = parse_session(&text, &ops).expect("clamped session parses");
        assert_eq!(active, 0);
    }
}
