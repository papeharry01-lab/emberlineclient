#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod lyrics;
mod spotify;
mod visual;

use std::{sync::mpsc, time::{Duration, Instant}};

use eframe::egui::{self, Color32, RichText};
use spotify::{Command, Now, Ui, Update};
use tokio::sync::mpsc::UnboundedSender;

struct App {
    cmd: UnboundedSender<Command>,
    rx: mpsc::Receiver<Update>,
    status: String,
    library: Vec<(String, String)>,
    queue: Vec<String>,
    now: Now,
    cover: Option<egui::TextureHandle>,
    colors: ([f32; 3], [f32; 3]),
    lyrics: Vec<(u32, String)>,
    position_ms: u32,
    since: Instant,
    playing: bool,
    link: String,
    volume: f32,
    shuffle: bool,
    visuals: bool,
    aurora: visual::Aurora,
    started: Instant,
}

fn clock(ms: u32) -> String {
    format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
}

#[derive(Clone, Copy)]
enum Icon {
    Prev,
    Play,
    Pause,
    Next,
}

/// Drawn as shapes: the built-in font has no media symbols.
fn transport(ui: &mut egui::Ui, icon: Icon) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(32.0, 24.0), egui::Sense::click());
    let color = if response.hovered() { Color32::WHITE } else { Color32::from_gray(190) };
    let p = ui.painter();
    let c = rect.center();
    let triangle = |x: f32, dir: f32| {
        let points = vec![c + egui::vec2(x - 5.0 * dir, -7.0), c + egui::vec2(x + 6.0 * dir, 0.0), c + egui::vec2(x - 5.0 * dir, 7.0)];
        p.add(egui::Shape::convex_polygon(points, color, egui::Stroke::NONE));
    };
    let bar = |x: f32, w: f32| {
        p.rect_filled(egui::Rect::from_center_size(c + egui::vec2(x, 0.0), egui::vec2(w, 14.0)), 1.0, color);
    };
    match icon {
        Icon::Play => triangle(0.0, 1.0),
        Icon::Pause => (bar(-4.0, 4.0), bar(4.0, 4.0)).1,
        Icon::Next => (triangle(-2.0, 1.0), bar(7.0, 3.0)).1,
        Icon::Prev => (triangle(2.0, -1.0), bar(-7.0, 3.0)).1,
    }
    response
}

impl App {
    fn position(&self) -> u32 {
        let extra = if self.playing { self.since.elapsed().as_millis() as u32 } else { 0 };
        (self.position_ms + extra).min(self.now.duration_ms)
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(u) = self.rx.try_recv() {
            match u {
                Update::Status(s) => self.status = s,
                Update::Library(l) => self.library = l,
                Update::Queue(q) => self.queue = q,
                Update::QueueName { index, name } => {
                    if let Some(slot) = self.queue.get_mut(index) {
                        *slot = name;
                    }
                }
                Update::Track(n) => {
                    self.now = n;
                    self.position_ms = 0;
                    self.since = Instant::now();
                }
                Update::Cover(bytes) => {
                    if let Ok(img) = image::load_from_memory(&bytes) {
                        let rgb = img.to_rgb8();
                        self.colors = visual::palette(&rgb);
                        let size = [rgb.width() as usize, rgb.height() as usize];
                        let tex = egui::ColorImage::from_rgb(size, rgb.as_raw());
                        self.cover = Some(ctx.load_texture("cover", tex, egui::TextureOptions::LINEAR));
                    }
                }
                Update::Position { ms, playing } => {
                    self.position_ms = ms;
                    self.since = Instant::now();
                    self.playing = playing;
                }
                Update::Lyrics(l) => self.lyrics = l,
            }
        }
    }

    fn send(&self, c: Command) {
        let _ = self.cmd.send(c);
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.heading("Emberline");
        let edit = ui.add(egui::TextEdit::singleline(&mut self.link).hint_text("Paste a Spotify link"));
        if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            match spotify::parse_link(&self.link) {
                Some(uri) => self.send(Command::Open(uri)),
                None => self.status = "That is not a Spotify link".into(),
            }
            self.link.clear();
        }
        if !self.status.is_empty() {
            ui.label(RichText::new(&self.status).small());
        }
        egui::ScrollArea::vertical().id_salt("library").max_height(ui.available_height() * 0.45).show(ui, |ui| {
            for (name, uri) in &self.library {
                if ui.selectable_label(false, name).clicked() {
                    let _ = self.cmd.send(Command::Open(uri.clone()));
                }
            }
        });
        if !self.queue.is_empty() {
            ui.separator();
            ui.label("Queue");
            let row = ui.text_style_height(&egui::TextStyle::Body);
            // show_rows only lays out what is on screen
            egui::ScrollArea::vertical().id_salt("queue").show_rows(ui, row, self.queue.len(), |ui, range| {
                for i in range {
                    let current = self.queue[i] == self.now.title;
                    if ui.add(egui::Button::selectable(current, &self.queue[i]).truncate()).clicked() {
                        let _ = self.cmd.send(Command::PlayIndex(i));
                    }
                }
            });
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        let mut pos = self.position();
        ui.horizontal(|ui| {
            ui.label(clock(pos));
            ui.spacing_mut().slider_width = (ui.available_width() - 60.0).max(50.0);
            let slider = ui.add(egui::Slider::new(&mut pos, 0..=self.now.duration_ms.max(1)).show_value(false));
            if slider.drag_stopped() || (slider.clicked() && !slider.dragged()) {
                self.send(Command::Seek(pos));
            }
            ui.label(clock(self.now.duration_ms));
        });
        ui.horizontal(|ui| {
            if ui.toggle_value(&mut self.shuffle, "Shuffle").changed() {
                self.send(Command::Shuffle(self.shuffle));
            }
            if transport(ui, Icon::Prev).clicked() {
                self.send(Command::Prev);
            }
            if transport(ui, if self.playing { Icon::Pause } else { Icon::Play }).clicked() {
                self.send(Command::Toggle);
            }
            if transport(ui, Icon::Next).clicked() {
                self.send(Command::Next);
            }
            ui.toggle_value(&mut self.visuals, "Visuals");
            ui.label("Volume");
            if ui.add(egui::Slider::new(&mut self.volume, 0.0..=1.0).show_value(false)).changed() {
                self.send(Command::Volume((self.volume * u16::MAX as f32) as u16));
            }
        });
        ui.add_space(6.0);
    }

    fn stage(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        let painter = ui.painter_at(rect);
        let time = if self.visuals { self.started.elapsed().as_secs_f32() } else { 0.0 };
        self.aurora.paint(&painter, rect, time, self.colors.0, self.colors.1);

        let art = (rect.width() * 0.32).min(rect.height() * 0.6).max(80.0);
        let art_rect = egui::Rect::from_min_size(rect.left_center() + egui::vec2(32.0, -art / 2.0 - 30.0), egui::vec2(art, art));
        if let Some(c) = &self.cover {
            egui::Image::new(c).corner_radius(18).paint_at(ui, art_rect);
        }
        let under = art_rect.left_bottom() + egui::vec2(0.0, 14.0);
        let title = painter.layout(self.now.title.clone(), egui::FontId::proportional(24.0), Color32::WHITE, art);
        let below = under + egui::vec2(0.0, title.size().y + 4.0);
        painter.galley(under, title, Color32::WHITE);
        painter.text(below, egui::Align2::LEFT_TOP, &self.now.artists, egui::FontId::proportional(16.0), Color32::from_white_alpha(170));

        let left = art_rect.right() + 40.0;
        let width = (rect.right() - left - 24.0).max(100.0);
        let pos = self.position();
        let Some(current) = self.lyrics.iter().rposition(|(t, _)| *t <= pos) else { return };
        let mut y = rect.center().y - 110.0;
        for i in current.saturating_sub(1)..(current + 3).min(self.lyrics.len()) {
            let (start, text) = &self.lyrics[i];
            let mut job = egui::text::LayoutJob::default();
            job.wrap.max_width = width;
            let font = egui::FontId::proportional(if i == current { 34.0 } else { 24.0 });
            let format = |c| egui::TextFormat::simple(font.clone(), c);
            if i == current {
                // LRCLIB times whole lines, so the fill across the line is an estimate.
                let end = self.lyrics.get(i + 1).map_or(start + 4000, |l| l.0);
                let part = ((pos - start) as f32 / (end.saturating_sub(*start).max(1)) as f32 * 1.1).min(1.0);
                let split = text.char_indices().nth((text.chars().count() as f32 * part) as usize).map_or(text.len(), |c| c.0);
                job.append(&text[..split], 0.0, format(Color32::WHITE));
                job.append(&text[split..], 0.0, format(Color32::from_white_alpha(90)));
            } else {
                job.append(text, 0.0, format(Color32::from_white_alpha(70)));
            }
            let galley = painter.layout_job(job);
            let h = galley.size().y;
            painter.galley(egui::pos2(left, y), galley, Color32::WHITE);
            y += h + 22.0;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.receive(&ctx);
        egui::Panel::left("side").default_size(230.0).show(ui, |ui| self.sidebar(ui));
        egui::Panel::bottom("controls").show(ui, |ui| self.controls(ui));
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.stage(ui));

        // Frame budget: nothing while paused or minimised, 30 fps with visuals on screen,
        // 10 fps otherwise. Input and Spotify events still repaint immediately.
        let (minimised, focused) = ctx.input(|i| (i.viewport().minimized == Some(true), i.viewport().focused != Some(false)));
        if self.playing && !minimised {
            let ms = match (self.visuals, focused) {
                (true, true) => 33,
                (true, false) => 66,
                (false, _) => 100,
            };
            ctx.request_repaint_after(Duration::from_millis(ms));
        }
    }
}

fn main() -> eframe::Result {
    // Pick the one TLS backend before anything opens a connection.
    let _ = rustls::crypto::ring::default_provider().install_default();
    std::panic::set_hook(Box::new(|info| spotify::log(&info.to_string())));
    let demo = std::env::args().any(|a| a == "--demo");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("Emberline").with_inner_size([1100.0, 680.0]).with_min_inner_size([760.0, 460.0]),
        depth_buffer: 0,
        stencil_buffer: 0,
        multisampling: 0,
        ..Default::default()
    };
    eframe::run_native("Emberline", options, Box::new(move |cc| {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let (tx, rx) = mpsc::channel();
        let (cmd, cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        let handle = Ui { tx, ctx: cc.egui_ctx.clone() };
        if demo {
            handle.send(Update::Track(Now { title: "Demo track".into(), artists: "Emberline".into(), album: String::new(), duration_ms: 200_000 }));
            handle.send(Update::Library(vec![("Demo playlist".into(), String::new())]));
            handle.send(Update::Lyrics(vec![(0, "This is where the line before sits".into()), (100, "The current line fills as the song plays".into()), (60_000, "And the next one waits underneath".into())]));
            handle.send(Update::Position { ms: 30_000, playing: true });
        } else {
            std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("runtime");
                let ui = handle.clone();
                let run = std::panic::AssertUnwindSafe(|| rt.block_on(spotify::run(cmd_rx, handle)));
                if std::panic::catch_unwind(run).is_err() {
                    ui.send(Update::Status(format!("Something broke. See {}", spotify::data_dir().join("error.log").display())));
                }
            });
        }
        Ok(Box::new(App {
            cmd, rx, status: String::new(), library: vec![], queue: vec![], now: Now::default(), cover: None,
            colors: ([0.95, 0.55, 0.62], [0.55, 0.35, 0.75]), lyrics: vec![], position_ms: 0, since: Instant::now(),
            playing: false, link: String::new(), volume: 0.5, shuffle: false, visuals: true,
            aurora: Default::default(), started: Instant::now(),
        }))
    }))
}
