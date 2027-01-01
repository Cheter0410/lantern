//! The window driven like a user would: Edit and Live mode.
//!
//! Set `LANTERN_SHOTS=<folder>` to also write a picture of every step there.

#![allow(clippy::expect_used)]

use super::App;
use crate::pptx::Transition;
use crate::show::TransitionCfg;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A small PDF with `n` pages, so no LibreOffice is needed.
pub(crate) fn pdf(n: usize) -> Vec<u8> {
    let mut objs: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        String::new(), // pages, filled in below
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
    ];
    let mut kids = Vec::new();
    for i in 0..n {
        let text = format!("BT /F1 96 Tf 200 250 Td (Folie {}) Tj ET", i + 1);
        objs.push(format!(
            "<< /Length {} >>\nstream\n{text}\nendstream",
            text.len()
        ));
        let content = objs.len();
        objs.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 960 540] \
             /Resources << /Font << /F1 3 0 R >> >> /Contents {content} 0 R >>"
        ));
        kids.push(format!("{} 0 R", objs.len()));
    }
    objs[1] = format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" "));
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .bytes(),
    );
    out
}

struct Shots(Option<PathBuf>);

impl Shots {
    fn take(&self, h: &mut Harness<'_, App>, name: &str) {
        let Some(dir) = &self.0 else { return };
        match h.render() {
            Ok(img) => {
                let _ = img.save(dir.join(format!("{name}.png")));
            }
            Err(e) => eprintln!("no picture of {name}: {e}"),
        }
    }
}

/// A left click at a point of the window (the slide list paints its rows itself).
fn click_at(h: &Harness<'_, App>, pos: egui::Pos2) {
    h.event(egui::Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
}

impl Shots {
    /// With pictures on: the box of pixels around `r` that differ from the
    /// background just outside it (the button as painted).
    fn painted(&self, h: &mut Harness<'_, App>, r: egui::Rect) -> Option<[u32; 4]> {
        self.0.as_ref()?;
        let img = h.render().ok()?;
        let ppp = img.width() as f32 / 1400.0;
        let px = |x: f32| (x * ppp).round() as u32;
        let (x0, y0, x1, y1) = (
            px(r.left() - 4.0),
            px(r.top() - 4.0),
            px(r.right() + 4.0),
            px(r.bottom() + 4.0),
        );
        let bg = *img.get_pixel(x0, y0);
        let mut b = [u32::MAX, u32::MAX, 0, 0];
        for y in y0..y1 {
            for x in x0..x1 {
                if *img.get_pixel(x, y) != bg {
                    b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
                }
            }
        }
        Some(b)
    }
}

fn run_until(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !done(h.state()) {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "waited for {what}"
        );
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    h.run_steps(3);
}

fn harness(dir: &Path) -> Harness<'static, App> {
    let file = dir.join("show.pdf");
    std::fs::write(&file, pdf(3)).expect("write pdf");
    harness_for(file)
}

fn harness_for(file: PathBuf) -> Harness<'static, App> {
    let mut b = Harness::builder().with_size([1400.0, 860.0]);
    if std::env::var_os("LANTERN_SHOTS").is_some() {
        b = b.wgpu();
    }
    b.build_eframe(move |cc| App::new(&cc.egui_ctx, Some(file)))
}

#[test]
fn live_mode_locks_the_show() {
    let dir = std::env::temp_dir().join(format!("lantern-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    // Keep the app's own settings (last file, mode) away from the real ones.
    super::set_test_config(dir.join("config"));
    let shots = Shots(std::env::var_os("LANTERN_SHOTS").map(PathBuf::from));
    if let Some(d) = &shots.0 {
        let _ = std::fs::create_dir_all(d);
    }

    let mut h = harness(&dir);
    run_until(&mut h, "the slides", |a| {
        a.slides.len() == 3 && a.thumbs.len() == 3
    });
    assert!(!h.state().live(), "starts in Edit");
    assert!(h.query_by_label("Open").is_some());

    // Edit: clicking a slide opens its settings.
    click_at(&h, egui::pos2(150.0, 116.0));
    h.run_steps(3);
    assert_eq!(h.state().selected, Some(0), "slide settings open in Edit");
    assert!(h.query_by_label("Show now").is_some());
    shots.take(&mut h, "1-edit-slide-settings");

    // Switch to Live with the button: settings close, Open is gone.
    h.get_by_label("Live").click();
    h.run_steps(3);
    assert!(h.state().live());
    assert_eq!(h.state().selected, None, "Live closes the slide settings");
    assert!(h.query_by_label("Show now").is_none());
    assert!(h.query_by_label("Open").is_none());
    shots.take(&mut h, "2-live");

    // Live: clicking a slide does not open its settings, the show still runs.
    click_at(&h, egui::pos2(150.0, 116.0));
    h.run_steps(3);
    assert_eq!(h.state().selected, None, "no slide settings in Live");
    h.key_press(Key::Space);
    h.run_steps(3);
    assert_eq!(h.state().player.current, Some(0), "GO works in Live");
    run_until(&mut h, "the live and next pictures", |a| {
        a.fulls.contains_key(&0) && a.fulls.contains_key(&1)
    });
    // Hovering a button must not change its size (nothing moves).
    let button = h.get_by_label("Settings").rect();
    let before = shots.painted(&mut h, button);
    // Pointer in the top left corner, so the painted cursor stays inside.
    h.event(egui::Event::PointerMoved(
        button.left_top() + egui::vec2(2.0, 2.0),
    ));
    h.run_steps(3);
    let after = shots.painted(&mut h, button);
    assert_eq!(before, after, "the painted button keeps its size on hover");
    let v = h.ctx.global_style().visuals.clone();
    for w in [&v.widgets.hovered, &v.widgets.active, &v.widgets.inactive] {
        assert_eq!(w.expansion, 0.0, "buttons keep their size");
        assert_eq!(
            w.bg_stroke.width, 0.0,
            "no hover outline that shrinks the inside"
        );
    }
    shots.take(&mut h, "2b-live-running-hover");

    // GO- and GO+ side by side; Blackout and Reset set apart on the right.
    let back = h.get_by_label("GO\u{2212}").rect();
    let go = h.get_by_label_contains("GO+").rect();
    let blackout = h.get_by_label("Blackout").rect();
    let reset = h.get_by_label("Reset").rect();
    assert!(back.right() < go.left(), "GO- left of GO+");
    assert!(
        go.right() + 100.0 < blackout.left(),
        "Blackout far from GO+"
    );
    assert!(
        blackout.right() + 24.0 < reset.left(),
        "a clear gap between Blackout and Reset"
    );
    h.get_by_label("GO\u{2212}").click();
    h.run_steps(3);
    assert_eq!(
        h.state().player.current,
        Some(0),
        "GO- at the first slide stays"
    );
    h.get_by_label_contains("GO+").click();
    h.run_steps(3);
    assert_eq!(h.state().player.current, Some(1), "GO+ goes on");
    h.get_by_label("GO\u{2212}").click();
    h.run_steps(3);
    assert_eq!(h.state().player.current, Some(0), "GO- goes back");

    // Live: the settings can be looked at, not changed.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    h.run_steps(3);
    assert!(h.state().settings_open);
    assert!(h.query_by_label_contains("view only").is_some());
    shots.take(&mut h, "3-live-settings");
    h.key_press(Key::Escape);
    h.run_steps(3);

    // The mode is kept across a restart.
    drop(h);
    let mut h = harness(&dir);
    run_until(&mut h, "the slides again", |a| a.slides.len() == 3);
    assert!(h.state().live(), "Live is kept across restarts");

    // Cmd/Ctrl+E goes back to Edit.
    h.key_press_modifiers(Modifiers::COMMAND, Key::E);
    h.run_steps(3);
    assert!(!h.state().live());
    assert!(h.query_by_label("Open").is_some());
    shots.take(&mut h, "4-edit-again");

    let _ = std::fs::remove_dir_all(&dir);
}

fn clip_now(a: &App) -> Option<&crate::media::Playing> {
    a.video.as_ref().and_then(|v| v.playing.as_ref())
}

#[test]
fn plays_the_video_of_a_pptx() {
    if crate::office::find().is_none() || crate::media::ffmpeg().is_none() {
        eprintln!("skipped: needs LibreOffice and FFmpeg");
        return;
    }
    let dir = std::env::temp_dir().join(format!("lantern-video-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    super::set_test_config(dir.join("config"));
    let shots = Shots(std::env::var_os("LANTERN_SHOTS").map(PathBuf::from));
    if let Some(d) = &shots.0 {
        let _ = std::fs::create_dir_all(d);
    }
    let file = dir.join("video.pptx");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/video.pptx"),
        &file,
    )
    .expect("copy pptx");

    let mut h = harness_for(file);
    run_until(&mut h, "the slides and the clip", |a| {
        a.slides.len() >= 2 && a.loading.is_none() && a.clips.contains_key(&1)
    });
    assert!(
        h.state().clips[&1].is_ok(),
        "clip ready: {:?}",
        h.state().clips[&1].as_ref().err()
    );
    // Quiet tests: no sound on the real interface.
    h.state_mut().show.audio.enabled = false;

    // Edit: the video slide has its own settings.
    click_at(&h, egui::pos2(150.0, 196.0));
    h.run_steps(3);
    assert_eq!(h.state().selected, Some(1));
    assert!(h.query_by_label_contains("At the end").is_some());
    shots.take(&mut h, "5-video-slide-settings");
    // The file says "start after the slide"; here it waits for GO.
    h.state_mut().selected = None;
    let a = h.state_mut();
    if a.show.slides.len() < 2 {
        a.show.slides.resize_with(2, Default::default);
    }
    a.show.slides[1].video.start = crate::show::VideoStart::Go;
    h.state_mut().set_live(true);
    h.run_steps(2);

    h.key_press(Key::Space);
    h.run_steps(3);
    let go_without = h.get_by_label_contains("GO+").rect();
    let back_without = h.get_by_label("GO\u{2212}").rect();
    h.key_press(Key::Space);
    run_until(&mut h, "slide 2 live", |a| a.player.current == Some(1));
    h.run_steps(3);
    assert_eq!(
        h.get_by_label_contains("GO+").rect(),
        go_without,
        "GO+ stays where it is when a slide has a video"
    );
    assert_eq!(h.get_by_label("GO\u{2212}").rect(), back_without);
    assert!(h.state().go_starts_video(), "the video waits for GO");
    assert!(h.query_by_label_contains("Play video").is_some());
    let (len, playing) = h.state().video_left().expect("video length");
    assert!(!playing && len > 1.0, "length before start: {len}");
    shots.take(&mut h, "6-video-armed");

    h.key_press(Key::Space);
    run_until(&mut h, "video frames", |a| {
        a.video.as_ref().is_some_and(|v| v.overlay.is_some())
    });
    assert_eq!(h.state().player.current, Some(1), "GO played, did not skip");
    std::thread::sleep(Duration::from_millis(600));
    h.run_steps(3);
    let (left, playing) = h.state().video_left().expect("time left");
    assert!(playing && left < len, "counts down: {left} of {len}");
    shots.take(&mut h, "7-video-playing");

    // Transport: pause holds the time, the timeline jumps, K plays on.
    h.get_by_label("Pause").click();
    h.run_steps(3);
    assert!(clip_now(h.state()).expect("playing").is_paused());
    let held = clip_now(h.state()).expect("playing").position();
    std::thread::sleep(Duration::from_millis(400));
    h.run_steps(3);
    let now = clip_now(h.state()).expect("playing").position();
    assert!((now - held).abs() < 0.05, "paused: {held} -> {now}");
    assert!(h.query_by_label_contains("Resume").is_some());
    // Click at three quarters of the timeline (a 4 s clip: about 3 s).
    let line = h.get_by_label("Timeline").rect();
    click_at(
        &h,
        egui::pos2(line.left() + line.width() * 0.75, line.center().y),
    );
    run_until(&mut h, "the jump", |a| {
        a.video
            .as_ref()
            .and_then(|v| v.playing.as_ref())
            .is_some_and(|p| (p.position() - 3.0).abs() < 0.3)
    });
    assert!(
        clip_now(h.state()).expect("playing").is_paused(),
        "stays paused"
    );
    shots.take(&mut h, "7b-video-paused");
    h.key_press(Key::K);
    h.run_steps(3);
    assert!(
        !clip_now(h.state()).expect("playing").is_paused(),
        "K plays on"
    );
    h.get_by_label_contains("\u{2212}10").click();
    h.run_steps(3);
    assert!(
        clip_now(h.state()).expect("playing").position() < 0.5,
        "back to the start"
    );

    // Settings › Audio.
    h.state_mut().set_live(false);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    h.run_steps(3);
    h.get_by_label("Audio").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("Sample rate").is_some());
    shots.take(&mut h, "8-settings-audio");

    // Settings › Timecode: MTC from a MIDI input of this computer.
    h.get_by_label("Timecode").click();
    h.run_steps(3);
    h.get_by_label("MTC (MIDI input)").click();
    h.run_steps(3);
    assert_eq!(h.state().show.timecode.source, crate::show::TcSource::Midi);
    assert!(h.query_all_by_label_contains("IAC").next().is_some());
    shots.take(&mut h, "9-settings-mtc");

    // Settings › Output: the test picture, on the display and the preview.
    h.get_by_label("Output").click();
    h.run_steps(3);
    // Frame rate: by default the highest the display can (no display: 60).
    assert!(h.state().show.output.fps_auto);
    assert_eq!(h.state().output_fps(), 60);
    shots.take(&mut h, "9b-settings-output");
    h.state_mut().show.output.fps_auto = false;
    h.state_mut().show.output.fps = 25;
    assert_eq!(h.state().output_fps(), 25);
    h.state_mut().show.output.fps_auto = true;
    h.get_by_label("Test picture on the outputs").click();
    run_until(&mut h, "the test picture", |a| a.test.tex.is_some());
    h.key_press(Key::Escape);
    h.state_mut().set_live(true);
    std::thread::sleep(Duration::from_millis(100));
    h.run_steps(3);
    assert!(h.query_by_label_contains("Test picture on air").is_some());
    let n0 = h.state().test.frame();
    std::thread::sleep(Duration::from_millis(200));
    h.run_steps(3);
    assert!(h.state().test.frame() > n0, "the test picture moves on");
    assert_eq!(
        h.get_by_label_contains("GO+").rect(),
        go_without,
        "GO+ stays put with the test picture on"
    );
    shots.take(&mut h, "10-test-picture-live");
    // Off from the banner, also in Live.
    h.get_by_label("Turn off").click();
    h.run_steps(3);
    assert!(!h.state().test.on && h.state().test.tex.is_none());

    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

fn start_harness() -> Harness<'static, App> {
    let mut b = Harness::builder().with_size([1400.0, 860.0]);
    if std::env::var_os("LANTERN_SHOTS").is_some() {
        b = b.wgpu();
    }
    let mut h = b.build_eframe(|cc| App::new(&cc.egui_ctx, None));
    // Other tests share the settings folder: start clean.
    h.state_mut().settings = super::Settings::default();
    h.run_steps(2);
    h
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lantern-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    super::set_test_config(dir.join("config"));
    dir
}

#[test]
fn new_show_runs_the_setup_wizard() {
    use super::start::{Screen, Step};
    let dir = temp_dir("startscreen");
    let shots = Shots(std::env::var_os("LANTERN_SHOTS").map(PathBuf::from));
    if let Some(d) = &shots.0 {
        let _ = std::fs::create_dir_all(d);
    }
    let talk = dir.join("Talk.pdf");
    std::fs::write(&talk, pdf(3)).expect("write pdf");

    let mut h = start_harness();
    assert_eq!(h.state().screen, Screen::Start, "no file: the start screen");
    for l in ["New show", "Open show", "Migrate older show"] {
        assert!(h.query_by_label(l).is_some(), "{l}");
    }
    shots.take(&mut h, "s1-start");

    h.get_by_label("New show").click();
    h.run_steps(3);
    assert!(h.query_by_label("Create and set up").is_some());
    {
        let p = &mut h.state_mut().start.plan;
        // The file dialogs can't run in a test: fill in what they would.
        p.name = "Gala 2026".into();
        p.presentation = talk.clone();
        p.location = dir.join("shows");
    }
    h.run_steps(3);
    shots.take(&mut h, "s2-new-show");
    h.get_by_label("Create and set up").click();
    h.run_steps(3);
    let folder = dir.join("shows/Gala 2026");
    assert_eq!(h.state().screen, Screen::Wizard(Step::Output));
    assert!(folder.join("Talk.pdf").is_file(), "presentation copied in");
    assert!(talk.is_file(), "copy keeps the original");
    assert!(folder.join("Gala 2026.lantern").is_file());
    shots.take(&mut h, "s3-wizard-output");

    // Output → Audio → Timecode → Ready, and Back.
    h.get_by_label("Next").click();
    h.run_steps(3);
    assert_eq!(h.state().screen, Screen::Wizard(Step::Audio));
    // Also when Lantern was in Live with the show before.
    h.state_mut().settings.live = true;
    h.run_steps(2);
    h.get_by_label("Test outputs").click();
    h.run_steps(3);
    assert!(h.state().output_test.what().is_some());
    h.get_by_label("Stop test").click();
    h.run_steps(2);
    assert!(h.state().output_test.what().is_none());
    h.state_mut().settings.live = false;
    shots.take(&mut h, "s4-wizard-audio");
    h.get_by_label("Back").click();
    h.run_steps(3);
    assert_eq!(h.state().screen, Screen::Wizard(Step::Output));
    h.get_by_label("Next").click();
    h.run_steps(3);
    h.get_by_label("Next").click();
    h.run_steps(3);
    assert_eq!(h.state().screen, Screen::Wizard(Step::Timecode));
    h.get_by_label("LTC (Audio)").click();
    h.run_steps(3);
    shots.take(&mut h, "s5-wizard-timecode");
    h.get_by_label("Next").click();
    run_until(&mut h, "the slides", |a| a.slides.len() == 3);
    assert_eq!(h.state().screen, Screen::Wizard(Step::Ready));
    assert!(h.query_by_label("3 slides ready").is_some());
    shots.take(&mut h, "s6-wizard-ready");
    h.get_by_label("Open show").click();
    h.run_steps(3);
    assert_eq!(
        h.state().screen,
        Screen::Main,
        "the main window after the wizard"
    );
    assert_eq!(h.state().show.timecode.source, super::TcSource::Ltc);
    shots.take(&mut h, "s7-main");
    // The wizard's choices are in the show file.
    let saved = crate::show::Show::load(&folder.join("Gala 2026.lantern")).expect("show");
    assert_eq!(saved.timecode.source, super::TcSource::Ltc);

    // Back to the start screen: the show is under Recent.
    h.get_by_label("Shows").click();
    h.run_steps(3);
    assert_eq!(h.state().screen, Screen::Start);
    assert_eq!(
        h.state().settings.recent.first(),
        Some(&folder.join("Gala 2026.lantern"))
    );
    shots.take(&mut h, "s8-start-recent");
    h.get_by_label("Gala 2026").click();
    h.run_steps(3);
    assert_eq!(h.state().screen, Screen::Main);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn migrates_an_older_show() {
    use super::start::Screen;
    let dir = temp_dir("migrateui");
    let shots = Shots(std::env::var_os("LANTERN_SHOTS").map(PathBuf::from));
    let pres = dir.join("Old Show.pdf");
    std::fs::write(&pres, pdf(2)).expect("write pdf");
    let mut old = crate::show::Show {
        presentation: pres.clone(),
        ..Default::default()
    };
    old.timecode.source = super::TcSource::Midi;
    old.save(&super::show_file_for(&pres)).expect("old show");

    let mut h = start_harness();
    h.get_by_label("Migrate older show").click();
    h.run_steps(3);
    h.state_mut().choose_old(&pres);
    h.state_mut().start.plan.location = dir.join("shows");
    h.run_steps(3);
    shots.take(&mut h, "s9-migrate");
    h.get_by_label("Migrate and open").click();
    h.run_steps(3);
    assert_eq!(
        h.state().screen,
        Screen::Main,
        "migrated shows open directly"
    );
    assert_eq!(h.state().show.timecode.source, super::TcSource::Midi);
    assert_eq!(
        h.state().show_file.as_deref(),
        Some(dir.join("shows/Old Show/Old Show.lantern").as_path())
    );
    assert!(pres.is_file(), "copied: the old show is still there");
    run_until(&mut h, "the slides", |a| a.slides.len() == 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn transport_layout_never_overlaps() {
    use super::TransportLayout as L;
    let mut w = 240.0;
    while w < 1800.0 {
        let l = L::for_width(w);
        assert!(l.go >= 100.0, "GO+ usable at {w}");
        if l.two_rows {
            assert!(
                l.left_width() <= w + 0.5 && l.right_width() <= w,
                "fits at {w}"
            );
        } else {
            assert!(
                l.left_width() + L::MIN_GAP + l.right_width() <= w + 0.5,
                "room between GO+ and Blackout at {w}: {l:?}"
            );
        }
        w += 7.0;
    }
    assert!(!L::for_width(1000.0).two_rows);
    assert!(L::for_width(380.0).two_rows);
}

/// Small windows (with the slide list and the slide settings open): GO−,
/// GO+, Blackout and Reset never run into each other.
#[test]
fn transport_fits_small_windows() {
    let dir = temp_dir("smallwin");
    let shots = Shots(std::env::var_os("LANTERN_SHOTS").map(PathBuf::from));
    let mut h = harness(&dir);
    h.state_mut().settings.live = false;
    run_until(&mut h, "the slides", |a| a.slides.len() == 3);
    for (w, ht, settings) in [
        (1400.0, 860.0, false),
        (1100.0, 700.0, false),
        (1100.0, 700.0, true),
        (900.0, 600.0, false),
        (900.0, 600.0, true),
    ] {
        h.state_mut().selected = settings.then_some(0);
        h.set_size(egui::vec2(w, ht));
        h.run_steps(4);
        let name = format!("t-{w}x{ht}{}", if settings { "-settings" } else { "" });
        shots.take(&mut h, &name);
        let r = [
            h.get_by_label("GO\u{2212}").rect(),
            h.get_by_label_contains("GO+").rect(),
            h.get_by_label("Blackout").rect(),
            h.get_by_label("Reset").rect(),
        ];
        for (i, a) in r.iter().enumerate() {
            assert!(a.width() >= 60.0, "{name}: button {i} too small: {a:?}");
            for b in &r[i + 1..] {
                assert!(!a.intersects(*b), "{name}: {a:?} and {b:?} overlap");
            }
        }
        // On one row: a real gap between GO+ and Blackout.
        if (r[1].center().y - r[2].center().y).abs() < 1.0 {
            assert!(
                r[2].left() - r[1].right() >= 30.0,
                "{name}: GO+ next to Blackout"
            );
        }
        assert!(r[3].right() <= w, "{name}: Reset inside the window");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Problems with the outputs show in the top bar, with a list and the way
/// to the settings that fix them; they go when the problem goes.
#[test]
fn output_problems_show_in_the_top_bar() {
    use crate::show::{TcSource, Trigger};
    let dir = temp_dir("health");
    let shots = Shots(std::env::var_os("LANTERN_SHOTS").map(PathBuf::from));
    let mut h = harness(&dir);
    h.state_mut().settings.live = false;
    run_until(&mut h, "the slides", |a| a.slides.len() == 3);
    let wait = |h: &mut Harness<'_, App>| {
        // The look comes every half second.
        std::thread::sleep(Duration::from_millis(550));
        h.run_steps(3);
    };

    // A display that is not there (the test has none).
    h.state_mut().show.output.display = Some(1);
    wait(&mut h);
    assert!(
        h.query_by_label("Health: Display 2 is not connected")
            .is_some(),
        "the badge names the problem"
    );
    shots.take(&mut h, "h1-display-missing");

    // And slides on timecode that never comes: two problems.
    {
        let a = h.state_mut();
        a.show.timecode.source = TcSource::RtpMidi;
        a.show.timecode.rtp_port = 0;
        if let Some(s) = a.show.slides.get_mut(1) {
            s.trigger = Trigger::Timecode;
        }
    }
    wait(&mut h);
    assert!(h.query_by_label("Health: 2 problems").is_some());
    h.get_by_label("Health: 2 problems").click();
    h.run_steps(3);
    assert!(h.state().health.open);
    assert!(h.query_by_label("No timecode yet").is_some());
    shots.take(&mut h, "h2-list");
    h.get_by_label("Timecode settings").click();
    h.run_steps(3);
    assert!(h.state().settings_open && !h.state().health.open);
    assert!(h.state().settings_tab == super::SettingsTab::Timecode);
    h.key_press(Key::Escape);
    h.run_steps(2);

    // Fixed: the badge goes.
    {
        let a = h.state_mut();
        a.settings_open = false;
        a.show.timecode.source = TcSource::Off;
        a.show.output.display = None;
        a.show.output.ndi = true;
        a.show.output.ndi_name = "Health test".into();
    }
    wait(&mut h);
    let titles: Vec<String> = h
        .state()
        .health
        .monitor
        .issues
        .iter()
        .map(|i| i.title.clone())
        .collect();
    assert!(
        !titles
            .iter()
            .any(|t| t.contains("Display") || t.contains("timecode")),
        "{titles:?}"
    );
    shots.take(&mut h, "h3-fixed");
    let _ = std::fs::remove_dir_all(dir);
}

/// The stage display as NDI pictures: drawn off screen on the GPU with the same layout as the
/// window, the slide and the countdown in it.
#[test]
fn stage_display_renders_off_screen_for_ndi() {
    let dir = temp_dir("stage-ndi");
    let mut h = harness(&dir);
    run_until(&mut h, "the slides", |a| a.slides.len() == 3);
    h.key_press(Key::Space);
    run_until(&mut h, "the pictures", |a| a.fulls.contains_key(&0));
    h.state_mut().stage.message = crate::stage::Message::new("Two minutes");
    let rs = egui_kittest::wgpu::create_render_state(
        egui_kittest::wgpu::default_wgpu_setup(),
        eframe::egui_wgpu::RendererOptions::default(),
    );
    let mut r = super::stagewin::StageRender::new(&rs, (1280, 720));
    let (scene, pics) = (h.state().stage_scene(), h.state().stage_pics());
    assert!(pics.cur.is_some(), "the slide now goes along");
    let px = r.draw_now(scene, pics).expect("a picture");
    assert_eq!(px.len(), 1280 * 720 * 4);
    if let Some(d) = std::env::var_os("LANTERN_SHOTS").map(PathBuf::from) {
        let _ = std::fs::create_dir_all(&d);
        if let Some(img) = image::RgbaImage::from_raw(1280, 720, px.clone()) {
            let _ = img.save(d.join("st4-stage-ndi.png"));
        }
    }
    let at = |x: usize, y: usize| {
        let i = (y * 1280 + x) * 4;
        [px[i], px[i + 1], px[i + 2]]
    };
    assert_eq!(at(2, 2), [6, 7, 9], "the stage background in the corner");
    // The message bar is amber (flashing towards white at first) under the clocks.
    let amber = (0..720).any(|y| {
        let [r, g, b] = at(640, y);
        r > 240 && g > 180 && u16::from(r) > u16::from(b) + 30
    });
    assert!(amber, "the message is on the picture");
    let _ = std::fs::remove_dir_all(dir);
}

/// The stage display: message and countdown from under the notes (also in
/// Live) and over OSC; the picture for the stage with notes, now and next.
#[test]
fn stage_display_shows_message_countdown_and_notes() {
    use crate::osc::StageCmd;
    let dir = temp_dir("stage");
    let shots = Shots(std::env::var_os("LANTERN_SHOTS").map(PathBuf::from));
    let mut h = harness(&dir);
    h.state_mut().settings.live = false;
    run_until(&mut h, "the slides", |a| a.slides.len() == 3);
    {
        let a = h.state_mut();
        a.slides[0].notes =
            "Welcome everyone – thank the sponsors.\n\nIntroduce the first speaker: \
                             Dr. Jane Miller, head of research. Keep it under a minute."
                .into();
        a.slides[1].title = "Agenda".into();
        a.show.stage.display = Some(1);
        a.show.stage.timer_minutes = 20;
    }
    h.key_press(Key::Space);
    run_until(&mut h, "the pictures", |a| {
        a.fulls.contains_key(&0) && a.fulls.contains_key(&1)
    });
    assert!(
        h.query_by_label("Message to the stage…").is_some() || h.query_by_label("Send").is_some(),
        "stage controls under the notes"
    );

    // Live: the message and the countdown still work.
    h.state_mut().set_live(true);
    h.state_mut().stage.draft = "5 minutes left – please wrap up".into();
    h.run_steps(2);
    h.get_by_label("Send").click();
    h.run_steps(3);
    assert_eq!(
        h.state().stage.message.as_ref().map(|m| m.text.as_str()),
        Some("5 minutes left – please wrap up")
    );
    assert!(h.state().stage.draft.is_empty());
    h.get_by_label("Start").click();
    h.run_steps(3);
    assert!(h.state().stage.timer.running());
    assert_eq!(h.state().stage.timer.length, 20.0 * 60.0);
    shots.take(&mut h, "st1-controls-live");

    // The stage picture, full size.
    h.state_mut().stage.preview = true;
    h.set_size(egui::vec2(1920.0, 1080.0));
    std::thread::sleep(Duration::from_millis(1100));
    h.run_steps(4);
    shots.take(&mut h, "st2-stage");
    h.state_mut().stage.message = None;
    h.state_mut().show.stage.next = false;
    h.run_steps(3);
    shots.take(&mut h, "st3-stage-no-next");
    h.state_mut().stage.preview = false;
    h.state_mut().show.stage.next = true;
    h.set_size(egui::vec2(1400.0, 860.0));

    // Over OSC (Show Master, Companion).
    let a = h.state_mut();
    a.stage_command(StageCmd::Message("Mic 2 is off".into()));
    assert_eq!(
        a.stage.message.as_ref().map(|m| m.text.as_str()),
        Some("Mic 2 is off")
    );
    a.stage_command(StageCmd::ClearMessage);
    assert!(a.stage.message.is_none());
    a.stage_command(StageCmd::TimerPause);
    assert!(!a.stage.timer.running());
    a.stage_command(StageCmd::TimerReset(Some(45)));
    assert_eq!(a.stage.timer.remaining(), 45.0 * 60.0);
    assert_eq!(a.show.stage.timer_minutes, 45);

    // Settings › Stage with its preview.
    a.set_live(false);
    a.settings_open = true;
    a.settings_tab = super::SettingsTab::Stage;
    h.run_steps(4);
    assert!(h.query_by_label("Notes size").is_some());
    shots.take(&mut h, "st4-settings");
    let _ = std::fs::remove_dir_all(dir);
}

fn http(port: u16, method: &str, path: &str, pin: &str, body: &str) -> (u16, String) {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).expect("connect");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: x\r\nX-Pin: {pin}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).expect("send");
    let mut out = Vec::new();
    s.read_to_end(&mut out).expect("read");
    let text = String::from_utf8_lossy(&out).to_string();
    let code = text
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let body = text
        .split_once("\r\n\r\n")
        .map(|x| x.1)
        .unwrap_or("")
        .to_string();
    (code, body)
}

fn web_harness(dir: &Path) -> (Harness<'static, App>, u16) {
    let mut h = harness(dir);
    h.state_mut().settings.live = false;
    run_until(&mut h, "the slides", |a| a.slides.len() == 3);
    {
        let a = h.state_mut();
        a.show.web.enabled = true;
        // A free port (the settings field holds 1024 and up).
        a.show.web.port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .map(|a| a.port())
            .expect("free port");
        a.slides[0].notes = "Welcome everyone – thank the sponsors.".into();
        a.slides[1].title = "Agenda".into();
    }
    h.run_steps(3);
    let port = h.state().web.server.as_ref().expect("web server").port;
    (h, port)
}

/// The phone presses GO, Blackout, sends a stage message – over HTTP, as
/// the page does; the state it reads follows the show; a PIN keeps others out.
#[test]
fn web_remote_controls_the_show() {
    let dir = temp_dir("web");
    let shots = Shots(std::env::var_os("LANTERN_SHOTS").map(PathBuf::from));
    let (mut h, port) = web_harness(&dir);
    let state = |h: &mut Harness<'_, App>| {
        // The state is handed over every 100 ms.
        std::thread::sleep(Duration::from_millis(120));
        h.run_steps(2);
        let (code, body) = http(port, "GET", "/api/state", "", "");
        assert_eq!(code, 200);
        serde_json::from_str::<serde_json::Value>(&body).expect("json")
    };
    let s = state(&mut h);
    assert_eq!(s["slide"], serde_json::Value::Null);
    assert_eq!(s["total"], 3);
    assert_eq!(s["go_what"], "Slide 1");

    assert_eq!(http(port, "POST", "/api/go", "", "").0, 200);
    run_until(&mut h, "GO from the phone", |a| a.player.current == Some(0));
    run_until(&mut h, "the pictures", |a| {
        a.fulls.contains_key(&0) && a.fulls.contains_key(&1)
    });
    let s = state(&mut h);
    assert_eq!(s["slide"], 1);
    assert_eq!(s["next"], 2);
    assert_eq!(s["next_title"], "Agenda");
    assert_eq!(s["notes"], "Welcome everyone – thank the sponsors.");
    let (code, _) = http(port, "GET", &format!("/img/now?v={}", s["pic_now"]), "", "");
    assert_eq!(code, 200, "the picture of the slide now");

    // Live mode: the remote still runs the show.
    h.state_mut().set_live(true);
    http(port, "POST", "/api/blackout", "", "");
    run_until(&mut h, "blackout from the phone", |a| a.player.blackout);
    http(port, "POST", "/api/message", "", "Mic 2 is off");
    run_until(&mut h, "the stage message", |a| a.stage.message.is_some());
    http(port, "POST", "/api/timer", "", "");
    run_until(&mut h, "the countdown", |a| a.stage.timer.running());
    let s = state(&mut h);
    assert_eq!(s["blackout"], true);
    assert_eq!(s["live"], true);
    assert_eq!(s["message"], "Mic 2 is off");

    // A PIN: the page asks for it, nothing goes without.
    h.state_mut().set_live(false);
    h.state_mut().show.web.pin = "4711".into();
    std::thread::sleep(Duration::from_millis(120));
    h.run_steps(2);
    assert_eq!(http(port, "POST", "/api/go", "", "").0, 403);
    assert_eq!(http(port, "POST", "/api/go", "4711", "").0, 200);
    run_until(&mut h, "GO with the PIN", |a| a.player.current == Some(1));

    // Settings › Network: address, QR code, devices.
    h.state_mut().settings_open = true;
    h.state_mut().settings_tab = super::SettingsTab::Network;
    h.run_steps(4);
    assert!(h.query_by_label("Scan with the phone, or open:").is_some());
    // Settings › Program: the NDI section.
    h.state_mut().settings_tab = super::SettingsTab::Program;
    h.run_steps(3);
    assert!(h.query_by_label("NDI SDK licence").is_some());
    h.state_mut().settings_tab = super::SettingsTab::Network;
    h.run_steps(3);
    assert_eq!(h.state().web.server.as_ref().map(|s| s.clients()), Some(1));
    shots.take(&mut h, "w1-settings");
    let _ = std::fs::remove_dir_all(dir);
}

/// Not a test: keeps a web remote running for a minute to look at the page
/// in a browser (`cargo test -- --ignored web_remote_demo --nocapture`).
#[test]
#[ignore]
fn web_remote_demo() {
    let dir = temp_dir("webdemo");
    let (mut h, port) = web_harness(&dir);
    h.state_mut().command(crate::osc::Command::Go);
    h.state_mut()
        .stage_command(crate::osc::StageCmd::Message("5 minutes left".into()));
    h.state_mut().stage.timer.start();
    {
        use crate::show::{Auto, TitleCfg};
        let a = h.state_mut();
        a.show.graphics.pause = dir.join("pause.png");
        a.show.slides[0].auto = Auto::After(600.0);
        a.show.graphics.titles = ["Änne Groß", "Bo Example"]
            .map(|n| TitleCfg {
                name: n.into(),
                role: "Speaker".into(),
            })
            .to_vec();
        a.show_title(Some(a.show.graphics.titles[0].clone()));
    }
    println!("WEB REMOTE http://127.0.0.1:{port}");
    let end = Instant::now()
        + Duration::from_secs(
            std::env::var("LANTERN_DEMO_SECS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(60),
        );
    while Instant::now() < end {
        h.step();
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// The show log writes down each cue with who sent it, blackout, the stage,
/// problems and when they went away, and notes – in the panel and in the
/// show folder.
#[test]
fn show_log_records_the_show() {
    use crate::showlog::Kind;
    let dir = temp_dir("log");
    let shots = Shots(std::env::var_os("LANTERN_SHOTS").map(PathBuf::from));
    let (mut h, port) = web_harness(&dir);
    assert!(
        h.query_by_label("Log").is_some(),
        "the button in the top bar"
    );
    h.get_by_label("Log").click();
    h.run_steps(3);
    assert!(h.state().log.open);
    assert!(h.query_by_label("Show log").is_some());

    h.state_mut().go();
    run_until(&mut h, "GO here", |a| a.player.current == Some(0));
    http(port, "POST", "/api/go", "", "");
    run_until(&mut h, "GO from the phone", |a| a.player.current == Some(1));
    h.state_mut().set_live(true);
    http(port, "POST", "/api/blackout", "", "");
    run_until(&mut h, "blackout", |a| a.player.blackout);
    http(port, "POST", "/api/blackout", "", "");
    run_until(&mut h, "blackout off", |a| !a.player.blackout);
    http(port, "POST", "/api/message", "", "Wrap up please");
    run_until(&mut h, "the stage message", |a| a.stage.message.is_some());
    // A problem, and gone again.
    h.state_mut().show.output.display = Some(4);
    std::thread::sleep(Duration::from_millis(550));
    h.run_steps(3);
    h.state_mut().show.output.display = None;
    h.state_mut().show.output.ndi = false;
    std::thread::sleep(Duration::from_millis(550));
    h.run_steps(3);
    h.state_mut().show.output.display = Some(0);
    std::thread::sleep(Duration::from_millis(550));
    h.run_steps(3);
    // A note, typed in.
    h.state_mut().log.draft = "Mic 3 dropped out".into();
    h.run_steps(2);
    h.get_by_label("Add").click();
    h.run_steps(3);
    shots.take(&mut h, "l1-log");

    let texts: Vec<String> = h
        .state()
        .log
        .log
        .entries
        .iter()
        .map(|e| e.text.clone())
        .collect();
    let has = |t: &str| texts.iter().any(|e| e.contains(t));
    assert!(has("opened"), "{texts:?}");
    assert!(has("Slide 1 – GO"), "{texts:?}");
    assert!(has("Slide 2 · Agenda – GO via web remote"), "{texts:?}");
    assert!(has("Live mode on"), "{texts:?}");
    assert!(has("Blackout on via web remote"), "{texts:?}");
    assert!(has("Blackout off via web remote"), "{texts:?}");
    assert!(
        has("Stage message: \"Wrap up please\" via web remote"),
        "{texts:?}"
    );
    assert!(has("Display 5 is not connected"), "{texts:?}");
    assert!(has("Fixed: Display 5 is not connected"), "{texts:?}");
    assert!(has("Mic 3 dropped out"), "{texts:?}");
    assert_eq!(h.state().log.log.count(Kind::Cue), 2, "{texts:?}");
    assert!(h.state().log.draft.is_empty());

    // In the show folder, for the report afterwards.
    let file = h.state().log.log.file().expect("a file").to_path_buf();
    assert!(file.starts_with(&dir) && file.parent().expect("folder").ends_with("Logs"));
    let text = std::fs::read_to_string(&file).expect("written");
    assert!(
        text.contains("CUE      Slide 2 · Agenda – GO via web remote"),
        "{text}"
    );
    assert!(text.contains("NOTE     Mic 3 dropped out"), "{text}");

    // Filter: problems only.
    h.state_mut().log.filter = super::logui::Filter::Problems;
    h.run_steps(3);
    assert!(h.query_by_label("Mic 3 dropped out").is_none());
    assert!(h.query_by_label("Display 5 is not connected").is_some());
    shots.take(&mut h, "l2-problems");
    let _ = std::fs::remove_dir_all(dir);
}

fn fake_display(n: usize, here: bool) -> super::Disp {
    super::Disp {
        name: format!("Screen {}", n + 1),
        pos: [n as f32 * 1920.0, 0.0],
        size: [1920.0, 1080.0],
        px: [1920, 1080],
        here,
        hz: Some(60),
        system: Some(n),
    }
}

/// The picture on more displays at once: chosen under "Also on", each one
/// gets an output window, and a missing one is a problem.
#[test]
fn several_outputs_show_the_same_picture() {
    let dir = temp_dir("outputs");
    let shots = Shots(std::env::var_os("LANTERN_SHOTS").map(PathBuf::from));
    let mut h = harness(&dir);
    h.state_mut().settings.live = false;
    run_until(&mut h, "the slides", |a| a.slides.len() == 3);
    {
        let a = h.state_mut();
        a.displays = (0..4).map(|i| fake_display(i, i == 0)).collect();
        // Not looked up again in the test (there is no real window).
        a.displays_at = Instant::now() + Duration::from_secs(3600);
        a.show.output.display = Some(1);
        a.settings_open = true;
        a.settings_tab = super::SettingsTab::Output;
    }
    h.run_steps(3);
    assert!(h.query_by_label("Also on").is_some());
    // The NDI licence: a link to ndi.video and the trademark.
    assert!(h.query_by_label("ndi.video").is_some());
    assert!(h.query_by_label(crate::ndi::TRADEMARK).is_some());
    h.get_by_label("Display 3").click();
    h.run_steps(2);
    h.get_by_label("Display 4").click();
    h.run_steps(2);
    assert_eq!(h.state().show.output.more, [2, 3]);
    assert_eq!(h.state().show.output.displays(), [1, 2, 3]);
    assert!(
        h.query_by_label("Displays 2, 3, 4").is_some(),
        "the top bar"
    );
    shots.take(&mut h, "o1-also-on");
    // An output window for each, after the moment they get to start.
    std::thread::sleep(Duration::from_millis(350));
    h.run_steps(3);
    let started: Vec<usize> = {
        let mut v: Vec<usize> = h.state().output_started.keys().copied().collect();
        v.sort_unstable();
        v
    };
    assert_eq!(started, [1, 2, 3]);
    assert_eq!(super::output_title(0), "Lantern Output");
    assert_eq!(super::output_title(2), "Lantern Output 3");

    // Display 4 unplugged: said in the top bar.
    h.state_mut().displays.truncate(3);
    h.state_mut().settings_open = false;
    std::thread::sleep(Duration::from_millis(550));
    h.run_steps(3);
    assert!(
        h.query_by_label("Health: Display 4 is not connected")
            .is_some(),
        "the badge names it"
    );
    shots.take(&mut h, "o2-missing");
    // Off under Also on: no window for it, no problem.
    h.state_mut().show.output.more.retain(|d| *d != 3);
    std::thread::sleep(Duration::from_millis(550));
    h.run_steps(3);
    assert!(h
        .query_by_label("Health: Display 4 is not connected")
        .is_none());
    assert!(!h.state().output_started.contains_key(&3));
    // The main output off: the others go with it.
    h.state_mut().show.output.display = None;
    h.run_steps(2);
    assert!(h.state().output_started.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// Share of nearly white pixels in a part of a picture (x0, y0, x1, y1 as
/// fractions).
fn white_share(img: &crate::deck::Image, r: [f32; 4]) -> f32 {
    let (w, h) = (img.w as f32, img.h as f32);
    let (x0, y0, x1, y1) = (
        (r[0] * w) as u32,
        (r[1] * h) as u32,
        (r[2] * w) as u32,
        (r[3] * h) as u32,
    );
    let mut white = 0;
    let mut all = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * img.w + x) * 4) as usize;
            let px = &img.rgba[i..i + 3];
            all += 1;
            if px.iter().all(|c| *c > 200) {
                white += 1;
            }
        }
    }
    white as f32 / all.max(1) as f32
}

/// A slide with builds: GO brings the box, then the bullets one by one, and
/// only then the next slide; GO− steps back; the pictures are the steps.
/// The motion that is running, held at `at` (0 to 1), as NDI sends it.
fn hold(h: &mut Harness<'_, App>, at: f32) -> crate::deck::Image {
    let (w, hh) = h.state().full_size;
    let a = &mut h.state_mut().on_air;
    let m = a.motion.clone().expect("a motion");
    // Long enough to stand still while a picture of the window is taken.
    a.fade = 100_000.0;
    a.since = Some(Instant::now() - Duration::from_secs_f32(100_000.0 * at));
    let (prev, cur) = (a.prev.clone(), a.cur.clone());
    let mut out = Vec::new();
    crate::motion::draw(
        &m.motion.frame(at, w as f32 / hh as f32),
        m.motion.area,
        |s| match s {
            crate::motion::Src::Prev => prev.as_ref().map(|f| &f.image),
            crate::motion::Src::Cur => cur.as_ref().map(|f| &f.image),
            crate::motion::Src::Pic(i) => m.motion.pics.get(i).map(|p| &p.image),
            _ => None,
        },
        0.0,
        w,
        hh,
        &mut out,
    );
    h.run_steps(2);
    crate::deck::Image {
        w,
        h: hh,
        rgba: std::sync::Arc::new(out),
    }
}

/// How far two pictures are apart, on average for each colour (0 to 255).
fn apart(a: &crate::deck::Image, b: &crate::deck::Image) -> f32 {
    let b = crate::deck::refit(b, a.w, a.h);
    let sum: u64 = a
        .rgba
        .iter()
        .zip(b.rgba.iter())
        .map(|(x, y)| u64::from(x.abs_diff(*y)))
        .sum();
    sum as f32 / a.rgba.len() as f32
}

fn save(dir: &Shots, img: &crate::deck::Image, name: &str) {
    if let Some(d) = &dir.0 {
        let _ = image::save_buffer(
            d.join(format!("{name}.png")),
            &img.rgba,
            img.w,
            img.h,
            image::ColorType::Rgba8,
        );
    }
}

/// Morph, shapes that move with a click, and a slide that pushes the other away.
#[test]
fn slides_and_shapes_move() {
    if crate::office::find().is_none() {
        eprintln!("skipped: needs LibreOffice");
        return;
    }
    let dir = temp_dir("motion");
    let shots = Shots(std::env::var_os("LANTERN_SHOTS").map(PathBuf::from));
    let file = dir.join("motion.pptx");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/motion.pptx"),
        &file,
    )
    .expect("copy pptx");
    let mut h = harness_for(file);
    h.state_mut().settings.live = false;
    run_until(&mut h, "the slides", |a| {
        a.slides.len() == 3 && a.loading.is_none() && a.deck.is_some()
    });
    assert_eq!(h.state().steps_of(2), 4);
    assert!(h.state().slides[1].morph.is_some());
    assert!(h.state().slides[2].builds.iter().all(|b| b.plan.is_some()));
    h.state_mut().go();
    h.run_steps(2);
    let names = ["morph", "push", "fly", "wipe", "float", "exit"];
    for (n, name) in names.iter().enumerate() {
        run_until(&mut h, "the pictures for the next GO", |a| {
            let (next, _) = a.motions_ahead();
            a.cue_page(a.next_cue())
                .is_some_and(|p| a.fulls.contains_key(&p))
                && next.pages.iter().all(|p| a.fulls.contains_key(p))
                && next.shapes.iter().all(|p| a.shapes.contains_key(p))
                && a.live_page() == a.on_air.page_now()
        });
        let before = h.state().on_air.cur.clone().expect("a slide");
        h.state_mut().go();
        h.run_steps(1);
        assert!(h.state().on_air.motion.is_some(), "{name}: a motion");
        // It begins as the picture before and ends as the new one: nothing jumps.
        let first = hold(&mut h, 0.0);
        let after = h.state().on_air.cur.clone().expect("a slide");
        if n >= 2 {
            // The shape is cut out closely: what is beside it does not move.
            let m = h.state().on_air.motion.clone().expect("a motion");
            let r = m.motion.pics.last().expect("a shape").rect;
            assert!((r[2] - r[0]) * (r[3] - r[1]) < 0.2, "{name}: {r:?}");
        }
        for at in [0.25, 0.5, 0.75] {
            let img = hold(&mut h, at);
            save(&shots, &img, &format!("m{n}-{name}-{at}"));
            if at == 0.5 {
                shots.take(&mut h, &format!("m{n}-{name}-window"));
                assert!(apart(&img, &before.image) > 0.02, "{name} moves");
                assert!(apart(&img, &after.image) > 0.02, "{name} moves");
            }
        }
        let last = hold(&mut h, 1.0);
        save(&shots, &first, &format!("m{n}-{name}-0"));
        save(&shots, &last, &format!("m{n}-{name}-1"));
        let (a, b) = (apart(&first, &before.image), apart(&last, &after.image));
        assert!(a < 1.5 && b < 1.5, "{name}: {a} {b}");
        let air = &mut h.state_mut().on_air;
        air.since = None;
        h.run_steps(2);
        assert!(h.state().on_air.motion.is_none());
    }
    // GO again right away: nothing waits for pictures.
    h.state_mut().player.show(None, Transition::Cut);
    h.state_mut().go();
    h.state_mut().go();
    h.run_steps(2);
    assert_eq!(h.state().player.current, Some(1));
}

/// An effect chosen in Lantern instead of the one in the file.
#[test]
fn a_transition_can_be_chosen() {
    use crate::motion::{Dir, Fx};
    let dir = temp_dir("effect");
    let shots = Shots(std::env::var_os("LANTERN_SHOTS").map(PathBuf::from));
    let mut h = show_of(&dir, 3);
    {
        let a = h.state_mut();
        a.settings.live = false;
        a.slides[1].transition = Transition::Effect(Fx::Cover(Dir::Up), 1.2);
        a.selected = Some(1);
    }
    h.run_steps(3);
    assert!(h.query_by_label("In the file: cover (up) 1.2 s").is_some());
    h.get_by_label("Effect").click();
    h.run_steps(3);
    // It begins with the one of the file.
    assert_eq!(
        h.state().show.slides[1].transition,
        TransitionCfg::Effect(Fx::Cover(Dir::Up), 0.7)
    );
    shots.take(&mut h, "effect-inspector");
    let text = serde_json::to_string(&h.state().show.slides[1].transition).expect("json");
    let back: TransitionCfg = serde_json::from_str(&text).expect("read again");
    assert_eq!(back, h.state().show.slides[1].transition);
    assert_eq!(
        h.state().transition_of(1),
        Transition::Effect(Fx::Cover(Dir::Up), 0.7)
    );
}

#[test]
fn builds_come_one_click_after_the_other() {
    if crate::office::find().is_none() {
        eprintln!("skipped: needs LibreOffice");
        return;
    }
    let dir = temp_dir("builds");
    let shots = Shots(std::env::var_os("LANTERN_SHOTS").map(PathBuf::from));
    let file = dir.join("builds.pptx");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/builds.pptx"),
        &file,
    )
    .expect("copy pptx");
    let mut h = harness_for(file);
    h.state_mut().settings.live = false;
    run_until(&mut h, "the slides", |a| {
        a.slides.len() == 3 && a.loading.is_none() && a.deck.is_some()
    });
    assert_eq!(h.state().deck.as_ref().map(|d| d.pages), Some(7));
    assert_eq!(h.state().first_page, [0, 1, 6]);
    assert_eq!(h.state().steps_of(1), 4);

    let go = |h: &mut Harness<'_, App>| {
        h.state_mut().go();
        h.run_steps(2);
    };
    go(&mut h);
    go(&mut h);
    assert_eq!(
        (h.state().player.current, h.state().player.step),
        (Some(1), 0)
    );
    run_until(&mut h, "the pictures", |a| {
        a.live_page().is_some_and(|p| a.fulls.contains_key(&p))
            && a.cue_page(a.next_cue())
                .is_some_and(|p| a.fulls.contains_key(&p))
    });
    assert!(h.query_by_label("GO+ Build 1/4").is_some());
    shots.take(&mut h, "b1-step0");
    // Box and bullets: not there yet.
    let box_r = [0.09, 0.69, 0.36, 0.78];
    let list_r = [0.45, 0.57, 0.95, 0.9];
    let page = |a: &App, p: usize| a.fulls.get(&p).map(|f| f.image.clone()).expect("picture");
    let step0 = page(h.state(), 1);
    let box_color = |img: &crate::deck::Image| {
        let (x, y) = ((0.2 * img.w as f32) as u32, (0.73 * img.h as f32) as u32);
        let i = ((y * img.w + x) * 4) as usize;
        [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2]]
    };
    assert!(
        white_share(&step0, list_r) < 0.001,
        "the bullets are invisible"
    );
    let bg = box_color(&step0);

    go(&mut h);
    assert_eq!(h.state().player.step, 1);
    go(&mut h);
    go(&mut h);
    run_until(&mut h, "step 3", |a| {
        a.live_page().is_some_and(|p| a.fulls.contains_key(&p))
    });
    shots.take(&mut h, "b2-step3");
    let step1 = page(h.state(), 2);
    assert_ne!(box_color(&step1), bg, "the box came with the first click");
    assert!(white_share(&step1, list_r) < 0.001);
    let step3 = page(h.state(), 4);
    let two = white_share(&step3, list_r);
    assert!(two > 0.005, "two bullets: {two}");
    let _ = box_r;

    go(&mut h);
    assert_eq!(h.state().player.step, 4);
    assert!(h.query_by_label("GO+ Slide 3").is_some());
    run_until(&mut h, "step 4", |a| a.fulls.contains_key(&5));
    let step4 = page(h.state(), 5);
    assert!(white_share(&step4, list_r) > two * 1.2, "the third bullet");

    // GO− : a build back, then the slide before finished.
    h.state_mut().back();
    h.run_steps(2);
    assert_eq!(
        (h.state().player.current, h.state().player.step),
        (Some(1), 3)
    );
    go(&mut h);
    go(&mut h);
    assert_eq!(h.state().player.current, Some(2));
    h.state_mut().back();
    h.run_steps(2);
    assert_eq!(
        (h.state().player.current, h.state().player.step),
        (Some(1), 4),
        "back to the slide before: finished"
    );
    // The log says which build.
    h.run_steps(2);
    assert!(
        h.state()
            .log
            .log
            .entries
            .iter()
            .any(|e| e.text.contains("build 2/4 – GO")),
        "{:?}",
        h.state().log.log.entries
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// What the screen reader sees: text, its rectangle in points, whether it is a label.
fn drawn(h: &Harness<'static, App>, scale: f32) -> Vec<(String, egui::Rect, bool)> {
    use egui_kittest::kittest::NodeT;
    let mut out = Vec::new();
    for node in h.root().children_recursive() {
        let n = node.accesskit_node();
        let Some(b) = n.bounding_box() else { continue };
        let text = n
            .label()
            .or_else(|| n.value())
            .unwrap_or_default()
            .to_string();
        if text.is_empty() {
            continue;
        }
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32 / scale, b.y0 as f32 / scale),
            egui::pos2(b.x1 as f32 / scale, b.y1 as f32 / scale),
        );
        out.push((text, rect, format!("{:?}", n.role()) == "Label"));
    }
    out
}

/// The start screen and a show in Edit and Live at the minimum size, 1280×720, 1920×1080 and
/// 2560×1440, each at 100, 150 and 200 % display scaling: nothing cut off, no texts on each other.
/// About 20 seconds: `cargo test -- --ignored every_size`.
#[test]
#[ignore]
fn every_size_and_scaling_fits() {
    let dir = temp_dir("sizes");
    let mut problems = Vec::new();
    for (w, h) in [
        (900.0, 600.0),
        (1280.0, 720.0),
        (1920.0, 1080.0),
        (2560.0, 1440.0),
    ] {
        for scale in [1.0f32, 1.5, 2.0] {
            let size = [(w / scale).max(900.0), (h / scale).max(600.0)];
            let name = format!("size-{}x{}@{scale}", size[0] as u32, size[1] as u32);
            let mut check = |h: &mut Harness<'static, App>, page: &str| {
                let window = h.ctx.content_rect();
                let mut items = drawn(h, scale);
                // The short notice after loading fades out by itself; it may lie over the notes.
                items.retain(|i| !i.0.contains(" loaded – "));
                assert!(items.len() > 5, "{page}: only {} texts seen", items.len());
                for p in crate::ui_kit::layout_problems(window, &items) {
                    problems.push(format!("{name} {page}: {p}"));
                }
                Shots(std::env::var_os("LANTERN_SHOTS").map(PathBuf::from))
                    .take(h, &format!("{name}-{page}"));
            };
            let build = |file: Option<PathBuf>| {
                let mut b = Harness::builder()
                    .with_size(egui::vec2(size[0], size[1]))
                    .with_pixels_per_point(scale);
                if std::env::var_os("LANTERN_SHOTS").is_some() {
                    b = b.wgpu();
                }
                b.build_eframe(move |cc| App::new(&cc.egui_ctx, file))
            };
            let mut h = build(None);
            h.state_mut().settings = super::Settings::default();
            h.run_steps(3);
            check(&mut h, "start");
            // Closing a window here waits minutes for its threads; the test process ends them.
            std::mem::forget(h);
            let file = dir.join("show.pdf");
            std::fs::write(&file, pdf(3)).expect("write pdf");
            let mut h = build(Some(file));
            run_until(&mut h, "the slides", |a| {
                a.slides.len() == 3 && a.thumbs.len() == 3
            });
            check(&mut h, "edit");
            h.get_by_label("Live").click();
            h.run_steps(3);
            check(&mut h, "live");
            std::mem::forget(h);
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Every page at the smallest window size (`LANTERN_SHOTS` keeps a picture of each): the main
/// window stays whole, whatever is open.
#[test]
fn every_page_in_the_smallest_window() {
    use super::{start::Screen, SettingsTab as T};
    let dir = temp_dir("smallest");
    let shots = Shots(std::env::var_os("LANTERN_SHOTS").map(PathBuf::from));
    let mut h = start_harness();
    h.set_size(egui::vec2(900.0, 600.0));
    h.state_mut().start.error = Some("Not there any more: /Volumes/Show/gala.lantern".into());
    h.run_steps(3);
    shots.take(&mut h, "m-start");
    h.state_mut().start.error = None;
    h.run_steps(2);
    h.get_by_label("New show").click();
    h.run_steps(3);
    shots.take(&mut h, "m-new");
    drop(h);

    let mut h = show_of(&dir, 3);
    h.set_size(egui::vec2(900.0, 600.0));
    let whole = |h: &Harness<'static, App>, page: &str| {
        let mut items = drawn(h, 1.0);
        // The short notices float over the page.
        items.retain(|i| !i.0.contains(" loaded – ") && !i.0.starts_with("Problem: "));
        let p = crate::ui_kit::layout_problems(h.ctx.content_rect(), &items);
        assert!(p.is_empty(), "{page}: {}", p.join("\n"));
    };
    h.run_steps(3);
    for (name, live) in [("edit", false), ("live", true)] {
        h.state_mut().settings.live = live;
        h.run_steps(3);
        whole(&h, name);
        shots.take(&mut h, &format!("m-{name}"));
        h.state_mut().log.open = true;
        h.run_steps(3);
        whole(&h, "log");
        shots.take(&mut h, &format!("m-{name}-log"));
        h.state_mut().log.open = false;
    }
    h.state_mut().settings.live = false;
    h.state_mut().selected = Some(1);
    h.state_mut().file_warning = Some(
        "The show file show.lantern is damaged. It is kept as show.damaged.lantern; the slides \
         start with fresh settings."
            .into(),
    );
    h.state_mut().changed_on_disk = true;
    h.state_mut().show.output.display = Some(1);
    h.state_mut().show.timecode.source = crate::show::TcSource::RtpMidi;
    h.state_mut().show.timecode.rtp_port = 0;
    h.state_mut().test.on = true;
    h.run_steps(4);
    whole(&h, "all at once");
    shots.take(&mut h, "m-all-at-once");
    h.state_mut().test.on = false;
    h.state_mut().selected = None;
    h.state_mut().file_warning = None;
    h.state_mut().changed_on_disk = false;
    h.state_mut().settings_open = true;
    h.state_mut().show.web.enabled = true;
    h.state_mut().show.web.port = 0;
    for (tab, name) in [
        (T::Output, "output"),
        (T::Audio, "audio"),
        (T::Timecode, "timecode"),
        (T::Stage, "stage"),
        (T::Network, "network"),
        (T::Program, "program"),
    ] {
        h.state_mut().settings_tab = tab;
        h.run_steps(4);
        assert!(h.query_by_label("Program").is_some(), "{name}: the pages");
        // The title bar is as wide as the window: a page wider than it sticks out.
        let widest = drawn(&h, 1.0)
            .iter()
            .filter(|i| i.2)
            .map(|i| i.1.right())
            .fold(0.0f32, f32::max);
        assert!(widest <= 890.0, "{name}: {widest}");
        shots.take(&mut h, &format!("m-settings-{name}"));
    }
    h.state_mut().settings_open = false;
    for step in [
        super::start::Step::Output,
        super::start::Step::Timecode,
        super::start::Step::Ready,
    ] {
        h.state_mut().screen = Screen::Wizard(step);
        h.run_steps(3);
        shots.take(&mut h, &format!("m-wizard-{step:?}"));
    }
    let _ = std::fs::remove_dir_all(dir);
}

// ---------------------------------------------------------------- what went wrong once

/// A show of `n` slides, loaded, in Edit.
fn show_of(dir: &Path, n: usize) -> Harness<'static, App> {
    let file = dir.join("show.pdf");
    std::fs::write(&file, pdf(n)).expect("write pdf");
    let mut h = harness_for(file);
    h.state_mut().settings.live = false;
    run_until(&mut h, "the slides", |a| a.slides.len() == n);
    h
}

fn wait(h: &mut Harness<'_, App>, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `/lantern/slide 99` in a show of three slides took the slide off the output.
#[test]
fn a_jump_to_a_slide_that_is_not_there_changes_nothing() {
    use crate::osc::Command;
    let dir = temp_dir("jump");
    let mut h = show_of(&dir, 3);
    h.state_mut().command(Command::Slide(1));
    h.state_mut().command(Command::Slide(98));
    h.run_steps(2);
    assert_eq!(h.state().player.current, Some(1));
    let _ = std::fs::remove_dir_all(dir);
}

/// A frame rate over 120 made a new NDI source with every picture of the window.
#[test]
fn ndi_at_a_high_frame_rate_is_one_source() {
    let dir = temp_dir("ndi-fps");
    let mut h = show_of(&dir, 3);
    {
        let o = &mut h.state_mut().show.output;
        o.ndi = true;
        o.ndi_name = "Fast source".into();
        o.fps_auto = false;
        o.fps = 144;
    }
    wait(&mut h, 400);
    assert_eq!(crate::ndi::fake::source("Fast source").made, 1);
    // Another size: the old source is gone before the new one with the same name comes
    // (else NDI calls it "Fast source (2)" and receivers lose it).
    h.state_mut().show.output.resolution = crate::show::Resolution::Hd720;
    run_until(&mut h, "a picture in the new size", |_| {
        crate::ndi::fake::source("Fast source").size == (1280, 720)
    });
    let s = crate::ndi::fake::source("Fast source");
    assert_eq!((s.made, s.most, s.alive), (2, 1, 1), "{s:?}");
    let _ = std::fs::remove_dir_all(dir);
}

/// A jump to a slide not drawn yet, or a change of the output size, went through black.
#[test]
fn the_output_holds_the_slide_until_the_next_one_is_drawn() {
    let dir = temp_dir("hold");
    let mut h = show_of(&dir, 9);
    {
        let o = &mut h.state_mut().show.output;
        o.ndi = true;
        o.ndi_name = "Holds".into();
        o.resolution = crate::show::Resolution::Hd1080;
    }
    h.state_mut().command(crate::osc::Command::Go);
    run_until(&mut h, "the first slide", |a| a.fulls.contains_key(&0));
    run_until(&mut h, "the slide on NDI", |_| {
        let s = crate::ndi::fake::source("Holds");
        s.sent > s.black + 3
    });
    let before = crate::ndi::fake::source("Holds");
    for n in [6, 3, 8, 1] {
        h.state_mut().command(crate::osc::Command::Slide(n));
        wait(&mut h, 250);
    }
    h.state_mut().show.output.resolution = crate::show::Resolution::Hd720;
    wait(&mut h, 600);
    let after = crate::ndi::fake::source("Holds");
    assert!(after.sent > before.sent);
    assert_eq!(after.black, before.black, "no black in between: {after:?}");
    // Reset still goes to black.
    h.state_mut().command(crate::osc::Command::Reset);
    // (However long the computer takes for it.)
    run_until(&mut h, "black after the reset", |_| {
        crate::ndi::fake::source("Holds").black > after.black
    });
    let _ = std::fs::remove_dir_all(dir);
}

/// A file that can't be opened left the slides of the show before under the new name; GO
/// would have played them.
#[test]
fn a_show_that_does_not_load_leaves_nothing_of_the_one_before() {
    let dir = temp_dir("stale");
    let mut h = show_of(&dir, 3);
    let bad = dir.join("Broken.pdf");
    std::fs::write(&bad, b"%PDF-1.4 not really").expect("write");
    let ctx = h.ctx.clone();
    h.state_mut().open(&bad, &ctx);
    h.state_mut().command(crate::osc::Command::Go);
    h.run_steps(2);
    assert_eq!(h.state().player.current, None, "nothing to play yet");
    run_until(&mut h, "the end of loading", |a| a.loading.is_none());
    assert!(h.state().load_error.is_some());
    h.state_mut().command(crate::osc::Command::Go);
    h.run_steps(2);
    assert_eq!(h.state().player.current, None);
    assert!(h.state().slides.is_empty() && h.state().deck.is_none());
    let _ = std::fs::remove_dir_all(dir);
}

/// A damaged show file next to a presentation was overwritten with an empty one.
#[test]
fn a_damaged_show_file_is_kept() {
    let dir = temp_dir("damaged-show");
    let bad = b"{ \"slides\": [ {\"title\": \"Intro\", ";
    std::fs::write(dir.join("show.lantern"), bad).expect("write");
    let mut h = show_of(&dir, 3);
    h.state_mut().show.osc_port = 0;
    let new = dir.join("show.lantern");
    run_until(&mut h, "a fresh show file", |_| {
        crate::show::Show::load(&new).is_ok()
    });
    let kept = std::fs::read_dir(&dir)
        .expect("folder")
        .flatten()
        .any(|e| std::fs::read(e.path()).is_ok_and(|b| b == bad));
    assert!(kept, "the damaged file is still there under some name");
    let _ = std::fs::remove_dir_all(dir);
}

/// Dragging a slider wrote the show file (and waited for the disk) with every picture.
#[cfg(unix)]
#[test]
fn a_drag_does_not_write_the_file_with_every_frame() {
    use std::os::unix::fs::MetadataExt;
    let dir = temp_dir("autosave");
    let mut h = show_of(&dir, 3);
    let file = dir.join("show.lantern");
    let ino = || std::fs::metadata(&file).map(|m| m.ino()).unwrap_or(0);
    let (mut writes, mut last) = (0, ino());
    let end = Instant::now() + Duration::from_millis(900);
    let mut n = 0;
    while Instant::now() < end {
        n += 1;
        h.state_mut().show.stage.notes_size = 20.0 + n as f32 / 10.0;
        h.step();
        std::thread::sleep(Duration::from_millis(5));
        if ino() != last {
            last = ino();
            writes += 1;
        }
    }
    assert!(n > 10 && writes <= 4, "{writes} writes in {n} frames");
    wait(&mut h, 1000);
    let size = h.state().show.stage.notes_size;
    let saved = crate::show::Show::load(&file).expect("show");
    assert_eq!(saved.stage.notes_size, size, "the last value is saved");
    // Closing right after a change loses nothing.
    h.state_mut().show.stage.notes_size = 77.0;
    h.step();
    drop(h);
    let saved = crate::show::Show::load(&file).expect("show");
    assert_eq!(saved.stage.notes_size, 77.0);
    let _ = std::fs::remove_dir_all(dir);
}

/// A key held down ran through the slides; Cmd+P, Cmd+B and Cmd+N moved the show.
#[test]
fn held_keys_and_shortcuts_do_not_move_the_show() {
    let dir = temp_dir("keys");
    let mut h = show_of(&dir, 9);
    let key = |h: &mut Harness<'_, App>, key: Key, pressed: bool, modifiers: Modifiers| {
        h.event(egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        });
        h.step();
    };
    for _ in 0..5 {
        key(&mut h, Key::Space, true, Modifiers::NONE);
    }
    key(&mut h, Key::Space, false, Modifiers::NONE);
    assert_eq!(h.state().player.current, Some(0), "held: one GO");
    for k in [Key::N, Key::P, Key::B, Key::ArrowRight, Key::Space] {
        h.key_press_modifiers(Modifiers::COMMAND, k);
        h.run_steps(2);
        assert_eq!(h.state().player.current, Some(0), "Cmd+{k:?}");
        assert!(!h.state().player.blackout, "Cmd+{k:?}");
    }
    h.key_press(Key::N);
    h.run_steps(2);
    assert_eq!(h.state().player.current, Some(1));
    let _ = std::fs::remove_dir_all(dir);
}

/// With the Lantern window minimised or covered (and the show on NDI) only `logic` runs: the
/// show has to go on.
#[test]
fn the_show_goes_on_while_the_window_is_hidden() {
    let dir = temp_dir("hidden");
    let mut h = show_of(&dir, 3);
    let tx = h.state().osc_tx.clone();
    tx.send(crate::osc::Command::Go).expect("send");
    let ctx = h.ctx.clone();
    let mut frame = eframe::Frame::_new_kittest();
    eframe::App::logic(h.state_mut(), &ctx, &mut frame);
    assert_eq!(h.state().player.current, Some(0));
    let _ = std::fs::remove_dir_all(dir);
}

/// The sound system stopped answering (an interface unplugged and plugged in again): the whole
/// window stood still with it, slides and remote control too.
#[test]
fn a_stuck_sound_system_does_not_stop_the_show() {
    let dir = temp_dir("stuck-sound");
    let mut h = show_of(&dir, 3);
    h.state_mut().audio = crate::audio::tests::Slow(None).output();
    h.state_mut().settings_open = true;
    h.state_mut().settings_tab = super::SettingsTab::Audio;
    let t = Instant::now();
    h.run_steps(5);
    h.get_by_label("Test outputs").click();
    h.get_by_label("Open again").click();
    h.run_steps(3);
    h.state_mut().command(crate::osc::Command::Go);
    h.state_mut().command(crate::osc::Command::Go);
    h.run_steps(3);
    assert_eq!(h.state().player.current, Some(1));
    assert!(t.elapsed() < Duration::from_secs(10));
    let t = Instant::now();
    drop(h);
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    let _ = std::fs::remove_dir_all(dir);
}

/// Closing: how long each part takes (it once took minutes in tests).
#[test]
fn closing_is_quick() {
    let dir = temp_dir("closing");
    let h = show_of(&dir, 3);
    let t = Instant::now();
    drop(h);
    println!("closed in {:?}", t.elapsed());
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    let _ = std::fs::remove_dir_all(dir);
}

/// A click on the window's close button in Live asks; the show goes on meanwhile.
#[test]
fn closing_in_live_asks_first() {
    let dir = temp_dir("close");
    let mut h = show_of(&dir, 3);
    let close = |h: &mut Harness<'_, App>| {
        h.input_mut()
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .events
            .push(egui::ViewportEvent::Close);
        h.step();
        let sent = h.output().viewport_output[&egui::ViewportId::ROOT]
            .commands
            .clone();
        if let Some(v) = h.input_mut().viewports.get_mut(&egui::ViewportId::ROOT) {
            v.events.clear();
        }
        sent
    };
    // Edit: closes at once.
    assert!(close(&mut h).is_empty());
    assert!(!h.state().ask_close);

    h.state_mut().settings.live = true;
    let sent = close(&mut h);
    assert!(
        sent.contains(&egui::ViewportCommand::CancelClose),
        "{sent:?}"
    );
    h.run_steps(3);
    h.get_by_label("Close Lantern");
    if let Some(d) = std::env::var_os("LANTERN_SHOTS").map(PathBuf::from) {
        if let Ok(img) = h.render() {
            let _ = img.save(d.join("close-question.png"));
        }
    }
    h.key_press(Key::Space);
    h.run_steps(2);
    assert_eq!(h.state().player.current, Some(0), "GO works behind it");
    h.get_by_label("Keep running").click();
    h.run_steps(3);
    assert!(h.query_by_label("Close Lantern").is_none());
    assert!(!h.state().close_ok);

    assert!(!close(&mut h).is_empty());
    h.run_steps(3);
    h.get_by_label("Close Lantern").click();
    h.run_steps(3);
    assert!(h.state().close_ok);
    assert!(close(&mut h).is_empty(), "closes now");
    let _ = std::fs::remove_dir_all(dir);
}

/// Space on a button chosen with Tab presses that button and is not a GO as well.
#[test]
fn one_key_does_one_thing() {
    let dir = temp_dir("one-key");
    let mut h = show_of(&dir, 5);
    // Clicking a button does not leave it in focus.
    h.get_by_label("Settings").click();
    h.run_steps(3);
    assert!(h.state().settings_open);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(!h.state().settings_open);
    h.key_press(Key::Space);
    h.run_steps(3);
    assert_eq!(h.state().player.current, Some(0));

    h.get_by_label("Settings").focus();
    h.run_steps(3);
    for k in [Key::Space, Key::Enter] {
        let was = h.state().settings_open;
        h.key_press(k);
        h.run_steps(3);
        assert_ne!(h.state().settings_open, was, "{k:?} presses the button");
        assert_eq!(h.state().player.current, Some(0), "{k:?} is no GO as well");
    }
    // The clicker's keys and the letters stay the show's.
    h.key_press(Key::PageDown);
    h.run_steps(3);
    assert_eq!(h.state().player.current, Some(1));
    // Escape lets go of the button.
    h.key_press(Key::Escape);
    h.run_steps(3);
    h.key_press(Key::Space);
    h.run_steps(3);
    assert_eq!(h.state().player.current, Some(2));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_picture_is_a_show_of_one_slide() {
    let dir = temp_dir("picture");
    let file = dir.join("Logo.PNG");
    let img = image::RgbImage::from_pixel(320, 180, image::Rgb([10, 200, 30]));
    img.save_with_format(&file, image::ImageFormat::Png)
        .expect("write picture");
    let mut h = harness_for(file);
    run_until(&mut h, "the picture", |a| a.slides.len() == 1);
    h.key_press(Key::Space);
    run_until(&mut h, "it on the output", |a| a.on_air.cur.is_some());
    assert_eq!(h.state().player.current, Some(0));
    assert_eq!(h.state().load_error, None);
    let _ = std::fs::remove_dir_all(dir);
}

// ---------------------------------------------------------------- the preview output

/// The next slide goes out by itself: over NDI and on its own display, not touched by a blackout,
/// never on a display the audience sees.
#[test]
fn the_preview_shows_what_go_brings() {
    let dir = temp_dir("preview");
    let shots = Shots(std::env::var_os("LANTERN_SHOTS").map(PathBuf::from));
    let mut h = show_of(&dir, 3);
    {
        let a = h.state_mut();
        a.displays = (0..4).map(|i| fake_display(i, i == 0)).collect();
        a.displays_at = Instant::now() + Duration::from_secs(3600);
        a.show.output.resolution = crate::show::Resolution::Hd720;
        a.show.output.display = Some(1);
        a.show.output.more = vec![2];
        a.show.preview.display = Some(3);
        a.show.preview.ndi = true;
        a.show.preview.ndi_name = "Next test".into();
    }
    let shows = |a: &App, page: usize| {
        let pic = a.fulls.get(&page).map(|f| f.id);
        pic.is_some() && a.preview.shown.as_ref().map(|f| f.id) == pic
    };
    // Nothing on air yet: the first slide is next.
    run_until(&mut h, "the first slide", |a| shows(a, 0));
    h.state_mut().command(crate::osc::Command::Go);
    run_until(&mut h, "the second slide", |a| shows(a, 1));
    assert_eq!(h.state().on_air.page_now(), Some(0), "the output is apart");
    run_until(&mut h, "NDI", |_| {
        let s = crate::ndi::fake::source("Next test");
        s.sent > s.black && s.size == (1280, 720)
    });
    let before = crate::ndi::fake::source("Next test");
    h.state_mut()
        .command(crate::osc::Command::Blackout(Some(true)));
    h.state_mut().show.output.resolution = crate::show::Resolution::Hd1080;
    run_until(&mut h, "the new size", |_| {
        crate::ndi::fake::source("Next test").size == (1920, 1080)
    });
    wait(&mut h, 300);
    let s = crate::ndi::fake::source("Next test");
    assert_eq!(s.black, before.black, "no black: {s:?}");
    assert_eq!((s.most, s.alive), (1, 1));
    h.state_mut()
        .command(crate::osc::Command::Blackout(Some(false)));

    // The window: on its own display, not on the output's or the stage's.
    assert_eq!(h.state().preview.started.map(|s| s.0), Some(3));
    for d in [1, 2] {
        h.state_mut().show.preview.display = Some(d);
        h.run_steps(2);
        assert!(h.state().preview.started.is_none(), "display {d}");
    }
    h.state_mut().show.preview.display = Some(3);
    h.state_mut().show.stage.display = Some(3);
    h.run_steps(2);
    assert!(h.state().preview.started.is_none());
    h.state_mut().show.stage.display = None;

    // The name of the output is taken.
    h.state_mut().show.preview.ndi_name = String::new();
    assert_eq!(h.state().preview_name(), "Lantern Preview");
    h.state_mut().show.output.ndi = true;
    h.state_mut().show.output.ndi_name = "Next test".into();
    h.state_mut().show.preview.ndi_name = "Next test".into();
    assert_eq!(h.state().preview_name(), "Next test Preview");
    h.state_mut().show.output.ndi = false;

    // The settings, saved with the show.
    h.state_mut().settings_open = true;
    h.state_mut().settings_tab = super::SettingsTab::Output;
    h.run_steps(4);
    assert!(h.query_by_label("send preview as").is_some());
    shots.take(&mut h, "pv1-settings");
    h.get_by_label("send preview as").scroll_to_me();
    h.run_steps(4);
    shots.take(&mut h, "pv2-settings-scrolled");

    // The end: nothing next.
    h.state_mut().command(crate::osc::Command::Slide(2));
    h.run_steps(3);
    assert!(h.state().preview.shown.is_none());
    h.state_mut().show.preview.ndi = false;
    h.run_steps(3);
    assert!(h.state().preview.sender.is_none());
    let _ = std::fs::remove_dir_all(dir);
}

/// The output test: before the show only, and it gives way to Live.
#[test]
fn the_output_test_is_blocked_in_live() {
    use crate::outputtest::What;
    let dir = temp_dir("output-test");
    let mut h = show_of(&dir, 2);
    h.state_mut().settings_open = true;
    h.state_mut().settings_tab = super::SettingsTab::Audio;
    h.run_steps(3);
    h.get_by_label("Test outputs").click();
    h.run_steps(2);
    assert_eq!(h.state().output_test.what(), Some(What::All));
    run_until(&mut h, "the left side", |a| {
        a.output_test.now() == Some("Lantern Output 1 Left")
    });
    Shots(std::env::var_os("LANTERN_SHOTS").map(PathBuf::from)).take(&mut h, "output-test");
    h.get_by_label("Only right").click();
    run_until(&mut h, "the right side", |a| {
        a.output_test.now() == Some("Lantern Output 2 Right")
    });
    // It repeats.
    wait(&mut h, 2500);
    assert_eq!(h.state().output_test.what(), Some(What::One(1)));
    h.state_mut().set_live(true);
    h.run_steps(2);
    assert_eq!(h.state().output_test.what(), None);
    h.state_mut().settings_open = true;
    h.run_steps(2);
    if let Some(b) = h.query_by_label("Test outputs") {
        b.click();
    }
    h.run_steps(2);
    assert_eq!(h.state().output_test.what(), None, "blocked in Live");

    // The test picture from outside: off always, on only before the show.
    let test = |on| crate::osc::Command::TestPicture(on);
    h.state_mut().command(test(true));
    assert!(!h.state().test.on);
    h.state_mut().set_live(false);
    h.state_mut().command(test(true));
    assert!(h.state().test.on);
    h.state_mut().set_live(true);
    h.state_mut().command(test(false));
    assert!(!h.state().test.on);
    drop(h);
    let _ = std::fs::remove_dir_all(dir);
}

#[path = "app_tests_run.rs"]
mod run;
