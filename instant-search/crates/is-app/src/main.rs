//! `instantsearch`: the search window (docs/decisions/0002).
//!
//! Type to see apps and Windows settings at once and files from goz as they
//! arrive. Up/Down move, Enter opens, Ctrl+Enter shows a file in Explorer,
//! Ctrl+Shift+C copies its path, Esc hides the window.
//!
//! On Windows one copy runs per session and stays in the tray: the hotkey
//! (Alt+Space, or Ctrl+Alt+Space if that is taken) or a click on the tray
//! icon shows the window; opening something, Esc, or clicking elsewhere
//! hides it. Launching it again shows the running copy. `--background`
//! starts hidden (used when it starts with Windows).
//!
//! `IS_TRACE=<file>` appends timings to that file.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod content;
mod files;
mod model;
#[cfg(windows)]
mod resident;

use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

use eframe::egui;
use is_providers::Item;

use content::Content;
use files::Files;
use model::{CONTENT_ROWS, FILE_ROWS, Model, Row};

const WIDTH: f32 = 680.0;
const HEIGHT: f32 = 460.0;
/// The session-wide name of the single running copy.
#[cfg(windows)]
const INSTANCE: &str = "InstantSearch";

fn main() -> eframe::Result {
    let started = Instant::now();
    let background = std::env::args().any(|a| a == "--background");

    #[cfg(windows)]
    let instance = match is_winfs::instance::Instance::acquire(INSTANCE) {
        Ok(is_winfs::instance::Acquire::First(instance)) => Some(instance),
        Ok(is_winfs::instance::Acquire::AlreadyRunning) => {
            // Bring up the copy that is already running, and leave.
            let _ = is_winfs::instance::request_show(INSTANCE);
            return Ok(());
        }
        Err(e) => {
            trace(&format!(
                "single-instance check failed, running anyway: {e}"
            ));
            None
        }
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("InstantSearch")
            .with_inner_size([WIDTH, HEIGHT])
            .with_resizable(false)
            .with_decorations(false)
            .with_always_on_top()
            .with_visible(!background),
        centered: true,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "InstantSearch",
        options,
        Box::new(move |cc| {
            let app = App::new(cc, started, !background);
            #[cfg(windows)]
            let app = app.resident(cc, instance);
            Ok(Box::new(app))
        }),
    )
}

struct App {
    model: Model,
    /// Settings at once, apps once their listing arrives.
    items: Vec<Item>,
    apps: Option<Receiver<std::io::Result<Vec<Item>>>>,
    files: Files,
    content: Content,
    #[cfg(windows)]
    resident: Option<resident::Resident>,
    /// The background content indexer this copy started, stopped on Quit.
    #[cfg(windows)]
    indexer: Option<Indexer>,
    visible: bool,
    /// The window has had keyboard focus since it was last shown, so losing
    /// it now means the user clicked elsewhere.
    had_focus: bool,
    /// Quit was chosen: let the close through instead of hiding.
    quitting: bool,
    started: Instant,
    traced_first_frame: bool,
    error: Option<String>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, started: Instant, visible: bool) -> App {
        use_windows_font(&cc.egui_ctx);
        let (send, apps) = channel();
        let ctx = cc.egui_ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(is_providers::apps());
            ctx.request_repaint();
        });
        let ctx = cc.egui_ctx.clone();
        App {
            model: Model::default(),
            items: is_providers::settings(),
            apps: Some(apps),
            files: Files::start(move || ctx.request_repaint(), FILE_ROWS),
            content: {
                let ctx = cc.egui_ctx.clone();
                // A few extra, since files already listed by name are left out.
                Content::start(
                    content_dir(),
                    move || ctx.request_repaint(),
                    CONTENT_ROWS * 2,
                )
            },
            #[cfg(windows)]
            resident: None,
            #[cfg(windows)]
            indexer: None,
            visible,
            had_focus: false,
            quitting: false,
            started,
            traced_first_frame: false,
            error: None,
        }
    }

    /// Adds the tray icon and hotkey, and lets later launches show this copy.
    #[cfg(windows)]
    fn resident(
        mut self,
        cc: &eframe::CreationContext<'_>,
        instance: Option<is_winfs::instance::Instance>,
    ) -> App {
        match resident::Resident::start(&cc.egui_ctx) {
            Ok(r) => {
                if let Some(instance) = instance {
                    let (requests, ctx) = (r.requests.clone(), cc.egui_ctx.clone());
                    instance.on_show_request(move || {
                        requests.ask(&requests.show);
                        ctx.request_repaint();
                    });
                    // `Instance` has no Drop: its mutex and event stay open
                    // until the process exits, which keeps later launches out.
                }
                trace(&format!("resident; hotkey {:?}", r.hotkey));
                self.resident = Some(r);
                self.indexer = start_indexer();
            }
            Err(e) => self.error = Some(format!("no tray icon or hotkey: {e}")),
        }
        self
    }

    /// Whether the window hides (resident in the tray) or closes for good.
    fn resident_mode(&self) -> bool {
        #[cfg(windows)]
        return self.resident.is_some();
        #[cfg(not(windows))]
        false
    }

    /// Brings the window up (asked for by the hotkey, the tray or a later
    /// launch; all of those exist on Windows only).
    #[cfg(windows)]
    fn show(&mut self, ctx: &egui::Context) {
        self.visible = true;
        self.had_focus = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }

    /// Hides the window and forgets the query, so the next show starts fresh.
    /// Without a tray to come back from, closes instead.
    fn hide(&mut self, ctx: &egui::Context) {
        if !self.resident_mode() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        self.visible = false;
        self.had_focus = false;
        self.error = None;
        self.model.set_query("", &self.items);
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }

    /// Takes in whatever the background threads have finished.
    fn receive(&mut self) {
        if let Some(rx) = &self.apps
            && let Ok(result) = rx.try_recv()
        {
            match result {
                Ok(apps) => {
                    trace(&format!(
                        "apps listed: {} after {:?}",
                        apps.len(),
                        self.started.elapsed()
                    ));
                    self.items.extend(apps);
                    self.model.rerank(&self.items);
                }
                Err(e) => self.error = Some(format!("could not list apps: {e}")),
            }
            self.apps = None;
        }
        for (query, answer) in self.files.answers() {
            self.model.set_files(&query, answer);
        }
        for (query, hits) in self.content.answers() {
            self.model.set_content(
                &query,
                hits.into_iter().map(|h| (h.path, h.snippet)).collect(),
            );
        }
    }

    /// Opens the selected row (or shows it in Explorer); hides the window
    /// if that worked.
    fn activate(&mut self, ctx: &egui::Context, reveal: bool) {
        let Some(row) = self.model.selected() else {
            return;
        };
        let outcome = match row {
            Row::Item(item) => is_providers::open(item),
            Row::File { path, .. } | Row::Content { path, .. } if reveal => {
                is_providers::reveal_path(path)
            }
            Row::File { path, .. } | Row::Content { path, .. } => is_providers::open_path(path),
        };
        match outcome {
            Ok(()) => self.hide(ctx),
            Err(e) => self.error = Some(format!("could not open {}: {e}", row.title())),
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        let pressed = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        if pressed(Modifiers::NONE, Key::Escape) {
            self.hide(ctx);
        }
        if pressed(Modifiers::NONE, Key::ArrowDown) {
            self.model.move_selection(1);
        }
        if pressed(Modifiers::NONE, Key::ArrowUp) {
            self.model.move_selection(-1);
        }
        if pressed(Modifiers::CTRL, Key::Enter) {
            self.activate(ctx, true);
        } else if pressed(Modifiers::NONE, Key::Enter) {
            self.activate(ctx, false);
        }
        if pressed(Modifiers::CTRL | Modifiers::SHIFT, Key::C)
            && let Some(row) = self.model.selected()
        {
            ctx.copy_text(row.copy_text().to_string());
        }
    }
}

impl App {
    /// Stops the indexer this copy started (if it is still running).
    #[cfg(windows)]
    fn stop_indexer(&mut self) {
        if let Some(mut indexer) = self.indexer.take() {
            let _ = indexer.child.kill();
            let _ = indexer.child.wait();
        }
    }
}

/// The background content indexer this copy started.
#[cfg(windows)]
struct Indexer {
    child: std::process::Child,
    /// Holds the indexer (and the PDF worker it starts) in a job that
    /// Windows closes when this process ends however it ends, so a crash or
    /// Task Manager here cannot leave the indexer running on its own.
    _job: Option<is_winfs::job::KillOnClose>,
}

/// Starts the background content indexer (`iscontent`, beside this program)
/// with no console window, tied to this process's lifetime. If one already
/// runs for this session it exits at once, so starting it is always safe.
#[cfg(windows)]
fn start_indexer() -> Option<Indexer> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let exe = std::env::current_exe()
        .ok()?
        .with_file_name("iscontent.exe");
    if !exe.is_file() {
        trace(&format!("no content indexer at {}", exe.display()));
        return None;
    }
    let child = match std::process::Command::new(&exe)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        Ok(child) => child,
        Err(e) => {
            trace(&format!("could not start the content indexer: {e}"));
            return None;
        }
    };
    // Straight after starting it: the indexer starts its PDF worker only
    // later, during its first refresh, so that worker joins the job too.
    let job = is_winfs::job::KillOnClose::new().and_then(|job| job.assign(&child).map(|()| job));
    let job = job
        .inspect_err(|e| trace(&format!("the indexer may outlive this program: {e}")))
        .ok();
    Some(Indexer { child, _job: job })
}

impl eframe::App for App {
    /// Quitting through the window system (not the tray) also stops the indexer.
    #[cfg(windows)]
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.stop_indexer();
    }

    /// Runs every frame, and also while hidden whenever a background thread
    /// (hotkey, tray, another launch) wakes the window.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        #[cfg(windows)]
        if let Some(r) = &self.resident {
            use resident::Requests;
            let requests = r.requests.clone();
            if Requests::take(&requests.autostart_clicked)
                && let Err(e) = r.apply_autostart()
            {
                self.error = Some(format!("start with Windows: {e}"));
            }
            if Requests::take(&requests.quit) {
                self.quitting = true;
                self.stop_indexer();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            if Requests::take(&requests.toggle) {
                if self.visible {
                    self.hide(ctx)
                } else {
                    self.show(ctx)
                }
            }
            if Requests::take(&requests.show) {
                self.show(ctx);
            }
        }
        // The window's own close button (or Alt+F4) hides it while resident.
        if ctx.input(|i| i.viewport().close_requested()) && self.resident_mode() && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide(ctx);
        }
        self.receive();
    }

    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        if !self.traced_first_frame {
            self.traced_first_frame = true;
            trace(&format!("first frame after {:?}", self.started.elapsed()));
        }
        #[cfg(windows)]
        if let Some(r) = &self.resident
            && let Some(asked) = r.requests.asked_at.lock().ok().and_then(|mut a| a.take())
        {
            trace(&format!(
                "frame {:?} after the show was asked for",
                asked.elapsed()
            ));
        }
        // Clicking elsewhere hides the window, as launchers do.
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(false));
        if focused {
            self.had_focus = true;
        } else if self.had_focus && self.visible {
            self.hide(ctx);
        }
        self.keys(ctx);

        egui::CentralPanel::default().show(root, |ui| {
            let search = egui::TextEdit::singleline(&mut self.model.query)
                .hint_text("Search apps, settings and files")
                .font(egui::FontId::proportional(22.0))
                .desired_width(f32::INFINITY)
                .margin(egui::vec2(10.0, 8.0));
            let response = ui.add(search);
            response.request_focus();
            if response.changed() {
                let query = self.model.query.clone();
                self.model.set_query(&query, &self.items);
                self.files.request(&query);
                self.content.request(&query);
            }
            ui.add_space(6.0);

            let mut clicked = None;
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .max_height(HEIGHT - 110.0)
                .show(ui, |ui| {
                    for (i, row) in self.model.rows().enumerate() {
                        if row_ui(ui, i, row, i == self.model.selected_index()).clicked() {
                            clicked = Some(i);
                        }
                    }
                });
            if let Some(i) = clicked {
                self.model.select(i);
                self.activate(ctx, false);
            }

            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                ui.weak(
                    "Enter open · Ctrl+Enter show in folder · Ctrl+Shift+C copy path · Esc close",
                );
                let note = self.error.as_deref().or(self.model.files_note.as_deref());
                if let Some(note) = note {
                    ui.colored_label(ui.visuals().warn_fg_color, note);
                }
            });
        });
    }
}

/// One result line: a kind badge, the name, and a dimmer detail.
fn row_ui(ui: &mut egui::Ui, index: usize, row: &Row, selected: bool) -> egui::Response {
    let fill = if selected {
        ui.visuals().selection.bg_fill
    } else {
        egui::Color32::TRANSPARENT
    };
    let frame = egui::Frame::new()
        .fill(fill)
        .corner_radius(6.0)
        .inner_margin(egui::vec2(8.0, 5.0));
    let inner = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.add_sized(
                [58.0, 18.0],
                egui::Label::new(egui::RichText::new(row.badge()).small().weak()),
            );
            ui.label(egui::RichText::new(row.title()).size(16.0).strong());
            if !row.detail().is_empty() {
                ui.add(egui::Label::new(egui::RichText::new(row.detail()).weak()).truncate());
            }
        });
    });
    let response = ui.interact(
        inner.response.rect,
        ui.make_persistent_id(("result-row", index)),
        egui::Sense::click(),
    );
    if selected {
        response.scroll_to_me(None);
    }
    response
}

/// The content index folder: `IS_CONTENT_DIR` if set, else the per-user default.
fn content_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("IS_CONTENT_DIR")
        .map(std::path::PathBuf::from)
        .or_else(is_content::default_dir)
}

/// Windows' own UI font first, egui's built-in fonts as the fallback.
fn use_windows_font(ctx: &egui::Context) {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let Ok(bytes) = std::fs::read(format!(r"{windir}\Fonts\segoeui.ttf")) else {
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts
        .font_data
        .insert("segoe".into(), egui::FontData::from_owned(bytes).into());
    if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        family.insert(0, "segoe".into());
    }
    ctx.set_fonts(fonts);
}

fn trace(line: &str) {
    if let Ok(path) = std::env::var("IS_TRACE") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "{line}");
        }
    }
}
