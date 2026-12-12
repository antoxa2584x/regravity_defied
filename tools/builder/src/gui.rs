//! The builder window: pick (or drop) a .mrg, review the validation, choose
//! platforms and options, and build — with live per-platform progress and the
//! full build log. The build runs on a worker thread and reports through the
//! same `engine::Event`s as the command line.

use crate::docker::Docker;
use crate::engine::{self, Event, Request, GAME_VERSION, MAX_NAME_LEN, TARGETS};
use crate::mrg;
use eframe::egui;
use egui::{Color32, RichText};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::Instant;

const APP_ICON_PNG: &[u8] = include_bytes!("../assets/app_icon.png");
const GREEN: Color32 = Color32::from_rgb(32, 176, 64);
const RED: Color32 = Color32::from_rgb(230, 80, 70);
const AMBER: Color32 = Color32::from_rgb(230, 170, 50);
const MAX_LOG_LINES: usize = 4000;

pub fn run(initial: Option<PathBuf>) -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(APP_ICON_PNG).ok();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("ReGravity Defied Builder")
        .with_inner_size([560.0, 720.0])
        .with_min_inner_size([460.0, 520.0])
        .with_drag_and_drop(true);
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "regravity-builder",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(&cc.egui_ctx, initial)))),
    )
}

enum DockerState {
    Checking(Receiver<Result<Docker, String>>),
    Ready(Docker),
    Missing(String),
}

struct Pack {
    path: PathBuf,
    data: Vec<u8>,
    report: mrg::Report,
}

#[derive(Clone)]
enum Status {
    Idle,
    Queued,
    Running(Instant),
    Done(Vec<PathBuf>),
    Failed(String),
}

enum Msg {
    Ev(Event),
    Finished(Result<Vec<PathBuf>, String>),
}

struct Running {
    rx: Receiver<Msg>,
    out_dir: PathBuf,
}

struct App {
    logo: egui::TextureHandle,
    pack: Option<Pack>,
    pack_error: Option<String>,
    name: String,
    targets: [bool; 4],
    batteryless: bool,
    out_dir: String,
    out_custom: bool,
    docker: DockerState,
    status: Vec<Status>,
    log: Vec<String>,
    running: Option<Running>,
    result: Option<(Result<Vec<PathBuf>, String>, PathBuf)>,
}

fn detect_docker(ctx: &egui::Context) -> DockerState {
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(Docker::detect());
        ctx.request_repaint();
    });
    DockerState::Checking(rx)
}

impl App {
    fn new(ctx: &egui::Context, initial: Option<PathBuf>) -> App {
        let img = image::load_from_memory(APP_ICON_PNG).expect("embedded icon").to_rgba8();
        let color = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
        let logo = ctx.load_texture("logo", color, egui::TextureOptions::NEAREST);

        let mut style = (*ctx.global_style()).clone();
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 4.0);
        style.visuals.selection.bg_fill = GREEN.gamma_multiply(0.8);
        style.visuals.hyperlink_color = GREEN;
        ctx.set_global_style(style);

        let mut app = App {
            logo,
            pack: None,
            pack_error: None,
            name: String::new(),
            targets: [true; 4],
            batteryless: false,
            out_dir: String::new(),
            out_custom: false,
            docker: detect_docker(ctx),
            status: vec![Status::Idle; TARGETS.len()],
            log: Vec::new(),
            running: None,
            result: None,
        };
        if let Some(p) = initial {
            app.load_pack(&p);
        }
        app
    }

    fn load_pack(&mut self, path: &Path) {
        if self.running.is_some() {
            return;
        }
        match std::fs::read(path) {
            Ok(data) => {
                let report = mrg::validate(&data);
                self.name = engine::default_name(path);
                self.pack = Some(Pack { path: path.to_path_buf(), data, report });
                self.pack_error = None;
                self.refresh_out_dir();
                self.status = vec![Status::Idle; TARGETS.len()];
                self.result = None;
            }
            Err(e) => self.pack_error = Some(format!("Can't read {}: {e}", path.display())),
        }
    }

    fn refresh_out_dir(&mut self) {
        if self.out_custom {
            return;
        }
        if let (Some(p), Ok(name)) = (&self.pack, engine::mod_name(&self.name, true)) {
            self.out_dir = engine::default_out_dir(&p.path, &name).display().to_string();
        }
    }

    fn name_check(&self) -> Result<String, String> {
        engine::mod_name(&self.name, true)
    }

    fn can_build(&self) -> Result<(), &'static str> {
        if self.running.is_some() {
            return Err("Building...");
        }
        let Some(pack) = &self.pack else { return Err("Choose a track pack first") };
        if pack.report.pack.is_none() {
            return Err("The track pack has errors");
        }
        if !matches!(self.docker, DockerState::Ready(_)) {
            return Err("Docker isn't ready");
        }
        if !self.targets.iter().any(|&t| t) {
            return Err("Select at least one platform");
        }
        if self.name_check().is_err() {
            return Err("Fix the mod name");
        }
        if self.out_dir.trim().is_empty() {
            return Err("Choose an output folder");
        }
        Ok(())
    }

    fn start_build(&mut self, ctx: &egui::Context) {
        let (DockerState::Ready(dock), Some(pack), Ok(name)) = (&self.docker, &self.pack, self.name_check()) else {
            return;
        };
        let req = Request {
            mrg: pack.data.clone(),
            name,
            targets: (0..TARGETS.len()).filter(|&i| self.targets[i]).collect(),
            out_dir: PathBuf::from(self.out_dir.trim()),
            batteryless: self.batteryless && self.targets[0],
            keep_work: false,
        };
        self.status = (0..TARGETS.len()).map(|i| if self.targets[i] { Status::Queued } else { Status::Idle }).collect();
        self.log.clear();
        self.result = None;
        let out_dir = req.out_dir.clone();
        let (tx, rx) = channel();
        let dock = *dock;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let ctx2 = ctx.clone();
            let result = engine::build(&req, dock, &mut |ev| {
                let _ = tx2.send(Msg::Ev(ev));
                ctx2.request_repaint();
            });
            let _ = tx.send(Msg::Finished(result));
            ctx.request_repaint();
        });
        self.running = Some(Running { rx, out_dir });
    }

    fn poll(&mut self) {
        if let DockerState::Checking(rx) = &self.docker {
            if let Ok(r) = rx.try_recv() {
                self.docker = match r {
                    Ok(d) => DockerState::Ready(d),
                    Err(e) => DockerState::Missing(e),
                };
            }
        }
        let mut finished = None;
        if let Some(run) = &self.running {
            while let Ok(msg) = run.rx.try_recv() {
                match msg {
                    Msg::Ev(Event::Info(s)) | Msg::Ev(Event::Log(s)) => self.log.push(s),
                    Msg::Ev(Event::TargetStarted(i)) => {
                        self.log.push(format!("=== Building {} ===", TARGETS[i].label));
                        self.status[i] = Status::Running(Instant::now());
                    }
                    Msg::Ev(Event::TargetFinished(i, r)) => {
                        self.status[i] = match r {
                            Ok(f) => Status::Done(f),
                            Err(e) => Status::Failed(e),
                        }
                    }
                    Msg::Finished(r) => finished = Some((r, run.out_dir.clone())),
                }
            }
            if self.log.len() > MAX_LOG_LINES {
                self.log.drain(..self.log.len() - MAX_LOG_LINES);
            }
        }
        if finished.is_some() {
            self.result = finished;
            self.running = None;
        }
    }

    fn header(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add(egui::Image::new(egui::load::SizedTexture::new(self.logo.id(), [44.0, 44.0])));
            ui.vertical(|ui| {
                ui.add_space(2.0);
                ui.label(RichText::new("ReGravity Defied Builder").size(20.0).strong());
                ui.label(RichText::new(format!("Build the game v{GAME_VERSION} with your own track pack")).weak());
            });
        });
    }

    fn docker_line(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            match &self.docker {
                DockerState::Checking(_) => {
                    ui.spinner();
                    ui.label("Looking for Docker...");
                }
                DockerState::Ready(d) => {
                    ui.label(RichText::new("●").color(GREEN));
                    ui.label(format!("Docker ready — {}", d.describe()));
                }
                DockerState::Missing(e) => {
                    ui.label(RichText::new("●").color(RED));
                    ui.label(RichText::new(e.clone()).color(RED)).on_hover_text(e.clone());
                }
            }
            if matches!(self.docker, DockerState::Missing(_)) && ui.button("Retry").clicked() {
                self.docker = detect_docker(ui.ctx());
            }
        });
    }

    fn pack_section(&mut self, ui: &mut egui::Ui, hovering: bool) {
        section(ui, "1", "Track pack");
        let stroke = if hovering { egui::Stroke::new(2.0, GREEN) } else { ui.visuals().widgets.noninteractive.bg_stroke };
        let mut browse = false;
        egui::Frame::group(ui.style()).stroke(stroke).inner_margin(12.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            match &self.pack {
                None => {
                    ui.vertical_centered(|ui| {
                        ui.add_space(6.0);
                        ui.label(RichText::new("Drop a .mrg file here").size(16.0));
                        ui.label(RichText::new("a Gravity Defied track pack with 3 leagues").weak());
                        ui.add_space(4.0);
                        browse = ui.button("Browse…").clicked();
                        ui.add_space(4.0);
                    });
                }
                Some(p) => {
                    ui.horizontal(|ui| {
                        let file = p.path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                        ui.label(RichText::new(file).strong()).on_hover_text(p.path.display().to_string());
                        ui.label(RichText::new(format!("{:.1} KB", p.data.len() as f64 / 1024.0)).weak());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            browse = ui.button("Change…").clicked();
                        });
                    });
                    match &p.report.pack {
                        Some(pack) => {
                            ui.horizontal(|ui| {
                                for (league, tracks) in mrg::LEAGUE_NAMES.iter().zip(&pack.leagues) {
                                    ui.label(RichText::new(format!("{league}: {} tracks", tracks.len())).monospace());
                                    ui.add_space(6.0);
                                }
                            });
                            ui.label(RichText::new("● Track pack OK").color(GREEN));
                        }
                        None => {
                            for e in &p.report.errors {
                                ui.label(RichText::new(format!("● {e}")).color(RED));
                            }
                        }
                    }
                    if !p.report.warnings.is_empty() {
                        egui::CollapsingHeader::new(
                            RichText::new(format!("● {} warning(s)", p.report.warnings.len())).color(AMBER),
                        )
                        .id_salt("warnings")
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical().max_height(110.0).show(ui, |ui| {
                                for w in &p.report.warnings {
                                    ui.label(RichText::new(w).small());
                                }
                            });
                        });
                    }
                }
            }
            if let Some(e) = &self.pack_error {
                ui.label(RichText::new(e).color(RED));
            }
        });
        if browse && self.running.is_none() {
            if let Some(path) = rfd::FileDialog::new().add_filter("Track pack", &["mrg"]).add_filter("All files", &["*"]).pick_file() {
                self.load_pack(&path);
            }
        }
    }

    fn options_section(&mut self, ui: &mut egui::Ui) {
        section(ui, "2", "Options");
        let busy = self.running.is_some();
        ui.add_enabled_ui(!busy, |ui| {
            egui::Grid::new("options").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label("Mod name");
                ui.vertical(|ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.name)
                            .desired_width(200.0)
                            .char_limit(MAX_NAME_LEN + 8)
                            .hint_text("e.g. hills"),
                    );
                    if r.changed() {
                        self.refresh_out_dir();
                    }
                    match self.name_check() {
                        Ok(n) if n != self.name => {
                            ui.label(RichText::new(format!("Will be used as \"{n}\"")).small().weak());
                        }
                        Ok(_) => {
                            ui.label(RichText::new(format!("Shown in game as \"{} MOD\"", self.name.to_uppercase())).small().weak());
                        }
                        Err(e) => {
                            ui.label(RichText::new(e).small().color(RED));
                        }
                    }
                });
                ui.end_row();

                ui.label("Platforms");
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        for (i, t) in TARGETS.iter().enumerate() {
                            ui.checkbox(&mut self.targets[i], t.short).on_hover_text(t.label);
                        }
                    });
                    ui.add_enabled(self.targets[0], egui::Checkbox::new(&mut self.batteryless, "Also a batteryless GBA ROM"))
                        .on_hover_text(
                            "Builds *_batteryless.gba for reproduction carts that have no save battery:\n\
                             the save goes to the cart's flash chip. Don't use it on EZ-Flash / EverDrive.",
                        );
                });
                ui.end_row();

                ui.label("Output folder");
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 90.0).max(120.0);
                    let full = self.out_dir.clone();
                    if ui.add(egui::TextEdit::singleline(&mut self.out_dir).desired_width(w)).on_hover_text(full).changed() {
                        self.out_custom = true;
                    }
                    if ui.button("Browse…").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            self.out_dir = dir.display().to_string();
                            self.out_custom = true;
                        }
                    }
                });
                ui.end_row();
            });
        });
    }

    fn build_section(&mut self, ui: &mut egui::Ui) {
        section(ui, "3", "Build");
        ui.horizontal(|ui| {
            let ready = self.can_build();
            let button = egui::Button::new(RichText::new("  Build  ").size(16.0).strong().color(Color32::WHITE))
                .fill(if ready.is_ok() { GREEN } else { ui.visuals().widgets.inactive.bg_fill })
                .min_size(egui::vec2(120.0, 34.0));
            let r = ui.add_enabled(ready.is_ok(), button);
            if let Err(why) = ready {
                r.on_disabled_hover_text(why);
                if self.running.is_none() {
                    ui.label(RichText::new(why).weak());
                }
            } else if r.clicked() {
                self.start_build(ui.ctx());
            }
            if self.running.is_some() {
                ui.spinner();
                ui.label("Building — this window stays responsive.");
            }
        });

        let any = self.status.iter().any(|s| !matches!(s, Status::Idle));
        if any {
            ui.add_space(4.0);
            egui::Frame::group(ui.style()).inner_margin(10.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (i, t) in TARGETS.iter().enumerate() {
                    match &self.status[i] {
                        Status::Idle => {}
                        Status::Queued => {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("○").weak());
                                ui.label(RichText::new(t.label).weak());
                            });
                        }
                        Status::Running(since) => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new(t.label).strong());
                                ui.label(RichText::new(format!("{:.0} s", since.elapsed().as_secs_f64())).weak());
                            });
                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
                        }
                        Status::Done(files) => {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("●").color(GREEN));
                                ui.label(t.label);
                                let names: Vec<String> = files.iter().filter_map(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
                                ui.label(RichText::new(names.join("  ")).small().weak());
                            });
                        }
                        Status::Failed(e) => {
                            let first = e.lines().next().unwrap_or("failed").to_string();
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("●").color(RED));
                                ui.label(t.label);
                                ui.label(RichText::new(first).color(RED)).on_hover_text(e.clone());
                            });
                        }
                    }
                }
                if let Some((result, dir)) = &self.result {
                    ui.separator();
                    ui.horizontal(|ui| {
                        match result {
                            Ok(files) => {
                                ui.label(RichText::new(format!("Done — {} file(s)", files.len())).color(GREEN).strong());
                            }
                            Err(e) => {
                                ui.label(RichText::new(e).color(RED).strong());
                            }
                        }
                        if dir.exists() && ui.button("Open output folder").clicked() {
                            open_folder(dir);
                        }
                    });
                }
            });
        }

        if !self.log.is_empty() {
            egui::CollapsingHeader::new("Build log").id_salt("log").default_open(false).show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(220.0)
                    .auto_shrink([false, true])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for l in &self.log {
                            ui.label(RichText::new(l).monospace().size(11.0));
                        }
                    });
                if ui.small_button("Copy log").clicked() {
                    ui.ctx().copy_text(self.log.join("\n"));
                }
            });
        }
    }
}

fn section(ui: &mut egui::Ui, number: &str, title: &str) {
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(number).color(Color32::WHITE).background_color(GREEN).strong().monospace());
        ui.label(RichText::new(title).size(15.0).strong());
    });
    ui.add_space(2.0);
}

fn open_folder(dir: &Path) {
    #[cfg(windows)]
    let cmd = "explorer";
    #[cfg(target_os = "macos")]
    let cmd = "open";
    #[cfg(all(unix, not(target_os = "macos")))]
    let cmd = "xdg-open";
    let _ = std::process::Command::new(cmd).arg(dir).spawn();
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll();
        let ctx = ui.ctx().clone();
        let (hovering, dropped) = ctx.input(|i| {
            (!i.raw.hovered_files.is_empty(), i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).next())
        });
        if let Some(path) = dropped {
            self.load_pack(&path);
        }

        egui::Panel::top("header").show(ui, |ui| {
            ui.add_space(8.0);
            self.header(ui);
            ui.add_space(6.0);
        });
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.add_space(2.0);
            self.docker_line(ui);
            ui.add_space(2.0);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                self.pack_section(ui, hovering);
                self.options_section(ui);
                self.build_section(ui);
                ui.add_space(8.0);
            });
        });
    }
}
