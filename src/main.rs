//! Lantern: presentation playback for live shows. Opens PowerPoint files
//! (through LibreOffice), plays them on a display and over NDI, slide by
//! slide with GO or on timecode (LTC, MIDI timecode over RTP-MIDI).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod acts;
mod adjust;
mod app;
mod audio;
mod builds;
mod deck;
mod devprobe;
mod graphics;
mod health;
mod layers;
mod media;
mod motion;
mod ndi;
mod net;
mod office;
mod osc;
mod outputtest;
mod platform;
mod pptx;
mod reel;
mod reorder;
mod saver;
mod show;
mod showfolder;
mod showlog;
mod speech;
mod stage;
mod suite_status;
mod terminal;
mod testpattern;
mod theme;
mod timecode;
mod ui_buttons;
mod ui_kit;
mod web;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("lantern {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let open = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .map(std::path::PathBuf::from);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Lantern")
        .with_app_id("lantern")
        .with_inner_size([1400.0, 860.0])
        .with_min_inner_size(MIN_SIZE)
        .with_drag_and_drop(true);
    if let Ok(img) = image::load_from_memory(include_bytes!("../assets/icon.png")) {
        let img = img.to_rgba8();
        let (w, h) = img.dimensions();
        viewport = viewport.with_icon(egui::IconData {
            rgba: img.into_raw(),
            width: w,
            height: h,
        });
    }
    // Where the window was last time (next to the settings).
    let window = ui_kit::window::Keeper::load(
        app::settings_file().and_then(|f| Some(f.parent()?.join("window.txt"))),
        MIN_SIZE,
    );
    let viewport = window.restore(viewport);
    suite_status::start("Lantern", env!("CARGO_PKG_VERSION"));
    eframe::run_native(
        "Lantern",
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(|cc| {
            let app = app::App::new(&cc.egui_ctx, open);
            Ok(Box::new(Window(app, window, 0)))
        }),
    )
}

/// The smallest the main window gets.
const MIN_SIZE: [f32; 2] = [900.0, 600.0];

/// The app, where its window is (saved on exit), and how often the Quit menu was looked for (done:
/// `u8::MAX`).
struct Window(app::App, ui_kit::window::Keeper, u8);

impl eframe::App for Window {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.0.logic(ctx, frame);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.0.ui(ui, frame);
        if self.2 < 100 {
            self.2 = if platform::quit_closes_window("Lantern") {
                u8::MAX
            } else {
                self.2 + 1
            };
        }
        self.1.track(ui.ctx());
        ui_kit::focus_ring(ui.ctx());
    }

    fn on_exit(&mut self) {
        self.0.save_now();
        self.1.write(true);
    }
}
