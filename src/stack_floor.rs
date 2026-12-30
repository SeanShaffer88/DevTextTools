//! Diagnostic-only, paired native GUI floor. Not a product feature.
//! Run only from exact fresh synthetic fixture folders under the guest TEMP.
use super::*;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

const FIXTURE_ROOT: &str = "DTTStackFloorQualification";
const REPARSE_POINT: u32 = 0x400;

#[derive(Clone, Copy)]
enum Mode {
    Full,
    Floor,
}

impl Mode {
    fn label(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Floor => "floor",
        }
    }

    fn folder(self) -> &'static str {
        match self {
            Self::Full => "Full",
            Self::Floor => "Floor",
        }
    }
}

fn refuse() -> ! {
    // No paths, input, or private state are reported on failure.
    eprintln!("Stack-floor diagnostic requires a fresh synthetic fixture and a fixed mode.");
    std::process::exit(2)
}

fn plain_path(path: &Path, directory: bool) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| {
        m.file_attributes() & REPARSE_POINT == 0
            && if directory { m.is_dir() } else { m.is_file() }
    })
}

fn fixture(mode: Mode) -> Option<PathBuf> {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    let temp = local.join("Temp");
    if std::env::var_os("USERNAME").as_deref() != Some(std::ffi::OsStr::new("QualificationQA"))
        || std::env::temp_dir().canonicalize().ok()? != temp.canonicalize().ok()?
        || !plain_path(&temp, true)
    {
        return None;
    }
    let root = temp.join(FIXTURE_ROOT);
    let expected = root.join(mode.folder());
    let cwd = std::env::current_dir().ok()?;
    let exe = std::env::current_exe().ok()?;
    if std::env::var_os("DEVTEXTTOOLS_DATA_DIR").is_some()
        || local.join("DevTextTools").try_exists().ok()?
        || local.join("Programs").join("DevTextTools").try_exists().ok()?
        || !plain_path(&root, true)
        || !plain_path(&expected, true)
        || !plain_path(&exe, false)
        || cwd.canonicalize().ok()? != expected.canonicalize().ok()?
        || exe.canonicalize().ok()? != expected.join("DevTextTools.exe").canonicalize().ok()?
    {
        return None;
    }
    let names = ["DevTextTools.exe", "LICENSE", "PORTABLE.txt", "README.md", "devtexttools-cli.exe"];
    let mut actual = Vec::new();
    for entry in fs::read_dir(&expected).ok()? {
        let entry = entry.ok()?;
        if !plain_path(&entry.path(), false) {
            return None;
        }
        actual.push(entry.file_name().into_string().ok()?);
    }
    actual.sort_unstable();
    if actual.len() != names.len() || actual.iter().map(String::as_str).ne(names) {
        return None;
    }
    Some(expected)
}

pub(super) fn run() -> eframe::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let mode = match args.as_slice() {
        [flag, value] if flag.to_str() == Some("--stack-floor-diagnostic") && value.to_str() == Some("full") => Mode::Full,
        [flag, value] if flag.to_str() == Some("--stack-floor-diagnostic") && value.to_str() == Some("floor") => Mode::Floor,
        _ => refuse(),
    };
    let fixture = fixture(mode).unwrap_or_else(|| refuse());
    let _instance = devtexttools::win32::acquire_single_instance().unwrap_or_else(|| refuse());
    // Bind both modes to a new empty data folder before any production
    // settings lookup; refuse rather than fall back to a legacy location.
    let data = fixture.join("data");
    if fs::create_dir(&data).is_err()
        || !plain_path(&data, true)
        || data.canonicalize().is_err()
        || paths::data_dir().canonicalize().ok() != data.canonicalize().ok()
        || saved_window_geom().is_some()
    {
        refuse();
    }
    let started = Instant::now();
    // Same title, icon, fresh viewport and NativeOptions as normal main.
    let viewport = egui::ViewportBuilder::default()
        .with_title("DevTextTools — every text & dev tool, offline")
        .with_icon(std::sync::Arc::new(egui::IconData {
            rgba: include_bytes!("../assets/icon-64.rgba").to_vec(),
            width: 64,
            height: 64,
        }))
        .with_min_inner_size(ui_layout::MIN_CLIENT)
        .with_clamp_size_to_monitor_size(true)
        .with_inner_size(ui_layout::DEFAULT_CLIENT);
    eframe::run_native(
        "DevTextTools",
        eframe::NativeOptions { viewport, ..Default::default() },
        Box::new(move |cc| {
            configure_style(&cc.egui_ctx);
            configure_fonts(&cc.egui_ctx);
            let scene = match mode {
                Mode::Full => Scene::Full(Box::new(App::default())),
                Mode::Floor => Scene::Floor(Floor::default()),
            };
            Ok(Box::new(DiagnosticApp {
                mode, fixture, started, scene, observations: Observations::default(),
            }))
        }),
    )
}

enum Scene {
    Full(Box<App>),
    Floor(Floor),
}

#[derive(Clone, Copy)]
struct Aggregate {
    elapsed_ms: u128,
    atlas: [usize; 2],
    atlas_rgba_bytes: Option<usize>,
    max_texture_side: usize,
    pixels_per_point: f32,
    logical_inner: Option<[f32; 2]>,
    logical_outer: Option<[f32; 2]>,
}

impl Aggregate {
    fn read(ctx: &egui::Context, started: Instant) -> Self {
        // Context::fonts is supported after a real UI pass has begun.
        // Do not clone the atlas image or force glyph creation.
        let atlas = ctx.fonts(|f| f.font_image_size());
        let (max_texture_side, pixels_per_point, logical_inner, logical_outer) = ctx.input(|i| {
            let viewport = i.viewport();
            let size = |r: egui::Rect| [r.width(), r.height()];
            (
                i.max_texture_side,
                i.pixels_per_point,
                viewport.inner_rect.map(size),
                viewport.outer_rect.map(size),
            )
        });
        Self {
            elapsed_ms: started.elapsed().as_millis(),
            atlas,
            atlas_rgba_bytes: atlas[0].checked_mul(atlas[1]).and_then(|n| n.checked_mul(4)),
            max_texture_side, pixels_per_point, logical_inner, logical_outer,
        }
    }

    fn json(self) -> serde_json::Value {
        serde_json::json!({
            "elapsed_ms": self.elapsed_ms,
            "atlas": self.atlas,
            "atlas_rgba_bytes_one_cpu_image_estimate": self.atlas_rgba_bytes,
            "reported_max_texture_side": self.max_texture_side,
            "egui_pixels_per_point": self.pixels_per_point,
            "egui_logical_inner": self.logical_inner,
            "egui_logical_outer": self.logical_outer,
        })
    }
}

#[derive(Default)]
struct Observations {
    updates: u64,
    first: Option<Aggregate>,
    last: Option<Aggregate>,
    max_atlas: Option<Aggregate>,
}

impl Observations {
    fn record(&mut self, value: Aggregate) {
        self.updates = self.updates.saturating_add(1);
        self.first.get_or_insert(value);
        self.last = Some(value);
        if self.max_atlas.map_or(true, |m| value.atlas_rgba_bytes > m.atlas_rgba_bytes) {
            self.max_atlas = Some(value);
        }
    }
}

struct DiagnosticApp {
    mode: Mode,
    fixture: PathBuf,
    started: Instant,
    scene: Scene,
    observations: Observations,
}

impl DiagnosticApp {
    fn save_receipt(&self) -> std::io::Result<()> {
        let data = self.fixture.join("data");
        if !data.try_exists()? {
            fs::create_dir(&data)?;
        }
        if !plain_path(&data, true) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "fixture data directory"));
        }
        let floor_observations = match &self.scene {
            Scene::Full(_) => serde_json::Value::Null,
            Scene::Floor(floor) => serde_json::json!({
                "last_scene_compact": floor.last_compact,
                "last_scene_dual_editors": floor.last_dual,
                "interaction_observed": floor.interaction_observed,
            }),
        };
        let result = serde_json::json!({
            "schema": 1,
            "diagnostic_only": true,
            "release_qualified": false,
            "mode": self.mode.label(),
            "natural_update_count": self.observations.updates,
            "first": self.observations.first.map(Aggregate::json),
            "last": self.observations.last.map(Aggregate::json),
            "largest_atlas_seen": self.observations.max_atlas.map(Aggregate::json),
            "floor": floor_observations,
            "native_dpi_client_verified": false,
            "accesskit_feature_preserved": true,
        });
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(data.join("stack-floor-atlas.json"))?;
        serde_json::to_writer(&mut file, &result).map_err(std::io::Error::other)?;
        file.write_all(b"\n")?;
        file.sync_all()
    }
}

impl eframe::App for DiagnosticApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        match &mut self.scene {
            Scene::Full(app) => eframe::App::update(app.as_mut(), ctx, frame),
            Scene::Floor(floor) => floor.draw(ctx),
        }
        self.observations.record(Aggregate::read(ctx, self.started));
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Scene::Full(app) = &mut self.scene {
            eframe::App::on_exit(app.as_mut(), gl);
        }
        // Only normal exit; no instrumentation output during idle sampling.
        // Missing/refused receipt is a qualification hold.
        if self.save_receipt().is_err() {
            eprintln!("Stack-floor receipt unavailable.");
        }
    }
}

// The floor retains only fixture chrome and actual empty editor controls.
// It has no operation registry, tool callbacks, session, history or work tabs.
// A non-compact/non-dual final scene or interaction is a diagnostic HOLD.
#[derive(Default)]
struct Floor {
    input: String,
    output: String,
    search: String,
    paste_autorun: bool,
    startup_geometry_checked: bool,
    last_compact: bool,
    last_dual: bool,
    interaction_observed: bool,
}

impl Floor {
    // Same first-frame placement logic as App::update, without saving geometry.
    fn initial_geometry(&mut self, ctx: &egui::Context) {
        if self.startup_geometry_checked {
            return;
        }
        let (inner, outer, monitor, maximized, scale) = ctx.input(|i| {
            let v = i.viewport();
            (v.inner_rect, v.outer_rect, v.monitor_size, v.maximized, i.pixels_per_point)
        });
        if maximized == Some(true) {
            self.startup_geometry_checked = true;
        } else if let (Some(inner), Some(outer), Some(monitor)) = (inner, outer, monitor) {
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
                    let adjusted = ui_layout::startup_client(
                        [current.x, current.y], [monitor.x, monitor.y],
                    );
                    if [current.x, current.y] != adjusted {
                        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                            adjusted[0], adjusted[1],
                        )));
                    }
                }
                self.startup_geometry_checked = true;
            }
        }
    }

    fn draw(&mut self, ctx: &egui::Context) {
        self.initial_geometry(ctx);
        self.last_compact = ui_layout::compact_chrome(ctx.content_rect().width());
        egui::TopBottomPanel::top("header")
            .frame(egui::Frame::new().fill(SURFACE).inner_margin(egui::Margin::same(10)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("DevTextTools").size(20.0).strong());
                    // The title hover is not exercised in the blank fixture.
                    ui.label(egui::RichText::new("OFFLINE").size(12.0).color(GREEN).strong());
                    self.interaction_observed |= ui.add(egui::Button::new("Tool browser").selected(false)).clicked();
                    let history = "History (0)";
                    let search_width = (ui.available_width()
                        - btn_min_width(ui, history) - btn_min_width(ui, "Clear") - 16.0).max(140.0);
                    self.interaction_observed |= ui.add(
                        egui::TextEdit::singleline(&mut self.search)
                            .id(egui::Id::new("global-tool-search"))
                            .desired_width(search_width)
                            .hint_text("Search tools…   Ctrl+K"),
                    ).changed();
                    self.interaction_observed |= ui.add(egui::Button::new(history).selected(false))
                        .on_hover_text("Show or hide local run history").clicked();
                });
            });

        egui::TopBottomPanel::bottom("commands")
            .frame(egui::Frame::new().fill(SURFACE).inner_margin(egui::Margin::same(10)))
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    self.interaction_observed |= ui.add(egui::Button::new(
                        egui::RichText::new("Run  Ctrl+Enter").color(egui::Color32::BLACK).strong(),
                    ).fill(GREEN)).on_hover_text("Run the selected tool").clicked();
                    self.interaction_observed |= ui.button("Copy output").clicked();
                    self.interaction_observed |= ui.button("Output → Input")
                        .on_hover_text("Use output as input to another tool").clicked();
                    self.interaction_observed |= ui.button("Undo").clicked();
                    self.interaction_observed |= ui.button("Redo").clicked();
                    self.interaction_observed |= ui.button(egui::RichText::new("Clear").color(REDT))
                        .on_hover_text("Clear input, parameter and output. Undo can restore them.").clicked();
                    self.interaction_observed |= ui.menu_button("Files / PDF…", |ui| {
                        ui.label("Diagnostic only");
                    }).response.clicked();
                });
                ui.separator();
                ui.horizontal(|ui| {
                    self.interaction_observed |= ui.checkbox(&mut self.paste_autorun, "Auto-run on paste").changed();
                    ui.label(egui::RichText::new("Ready · local workspace").color(MUTED));
                });
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            let workbench_height = ui.available_height();
            egui::ScrollArea::vertical()
                .id_salt("workbench-scroll")
                .max_height(workbench_height)
                .auto_shrink([false, false])
                .show(ui, |ui| self.blank_tools(ui, workbench_height));
        });
        self.interaction_observed |= !self.input.is_empty() || !self.output.is_empty()
            || !self.search.is_empty() || self.paste_autorun;
    }

    fn blank_tools(&mut self, ui: &mut egui::Ui, workbench_height: f32) {
        const TITLE: &str = "JSON Format / Beautify";
        const DESCRIPTION: &str = "Pretty-print JSON with 2-space indent. Also validates it.";
        const ITEMS: [(usize, &str); 5] = [
            (0, TITLE),
            (1, "JSON Minify"),
            (2, "JSON Validate + Stats"),
            (3, "JSON Array → CSV"),
            (4, "CSV → JSON"),
        ];
        const DESCRIPTIONS: [&str; 5] = [
            DESCRIPTION,
            "Remove all unnecessary whitespace from JSON.",
            "Check JSON is valid and report its size, depth and counts.",
            "Convert a JSON array of flat objects to CSV.",
            "Convert CSV (first row = headers) to a JSON array.",
        ];
        let start_y = ui.cursor().top();
        ui.horizontal(|ui| {
            let category_label = "Developer / Format";
            let reserved = btn_min_width(ui, "More tools…") + 8.0;
            let ordered = ui_layout::quick_tools(&ITEMS, Some(0));
            let widths = ordered.iter().map(|(_, name)| btn_min_width(ui, name)).collect::<Vec<_>>();
            let count = ui_layout::quick_count(
                ui.available_width(), &widths, 8.0,
                reserved + btn_min_width(ui, category_label) + 8.0,
            );
            ui.label(egui::RichText::new(category_label).color(GREEN).strong());
            for (idx, name) in ordered.into_iter().take(count.min(5)) {
                self.interaction_observed |= ui.add(egui::Button::new(*name).selected(*idx == 0))
                    .on_hover_text(DESCRIPTIONS[*idx]).clicked();
            }
            self.interaction_observed |= ui.menu_button("More tools…", |ui| {
                ui.label("Diagnostic only");
            }).response.clicked();
        });
        ui.separator();
        ui.horizontal(|ui| {
            let width = (ui.available_width() - btn_min_width(ui, "+ New tab")
                - btn_min_width(ui, "Snippets…") - 22.0).max(80.0);
            egui::ScrollArea::horizontal().max_width(width).id_salt("worktabs").show(ui, |ui| {
                ui.horizontal(|ui| {
                    self.interaction_observed |= ui.add(egui::Button::new(TITLE).selected(true))
                        .on_hover_text("Switch work tab. Each tab keeps its own tool and text.").clicked();
                    let close_label = "Close JSON Format / Beautify";
                    let close = ui.small_button("x").on_hover_text(close_label);
                    close.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, close_label));
                    self.interaction_observed |= close.clicked();
                });
            });
            self.interaction_observed |= ui.button("+ New tab").on_hover_text("Open a new work tab").clicked();
            self.interaction_observed |= ui.menu_button("Snippets…", |ui| {
                ui.label("Diagnostic only");
            }).response.clicked();
        });
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(TITLE).strong().size(20.0).color(TEXT))
                .on_hover_text("[Developer / Format]  id: dev-json-pretty");
            self.interaction_observed |= ui.button("Add favorite")
                .on_hover_text("Add or remove this tool from the ★ Favorites category.").clicked();
        });
        ui.label(DESCRIPTION);
        ui.add_space(3.0);
        ui.add_space(4.0);
        self.last_dual = ui_layout::dual_editors(ui.available_width());
        let height = ui_layout::editor_height(workbench_height - (ui.cursor().top() - start_y));
        ui.columns(2, |cols| {
            App::editor(&mut cols[0], "Input", &mut self.input, "workbench-input", height);
            App::editor(&mut cols[1], "Output", &mut self.output, "workbench-output", height);
        });
    }
}
