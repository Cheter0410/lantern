//! A show with several presentations: order, skipping, finding.

use super::*;

fn shots() -> Shots {
    Shots(std::env::var_os("LANTERN_SHOTS").map(PathBuf::from))
}

/// Two PDFs one after the other: three slides and two.
fn two(name: &str) -> (PathBuf, Harness<'static, App>) {
    let dir = temp_dir(name);
    let mut h = show_of(&dir, 3);
    let second = dir.join("second talk.pdf");
    std::fs::write(&second, pdf(2)).expect("write");
    let ctx = h.ctx.clone();
    h.state_mut().set_live(false);
    h.state_mut().add_presentations(&[second], &ctx);
    run_until(&mut h, "both presentations", |a| {
        a.slides.len() == 5 && a.loading.is_none() && a.thumbs.len() == 5
    });
    (dir, h)
}

#[test]
fn go_runs_from_one_presentation_into_the_next() {
    let (dir, mut h) = two("several");
    shots().take(&mut h, "50-two-presentations");
    for want in 0..5 {
        h.key_press(Key::Space);
        h.run_steps(2);
        assert_eq!(h.state().player.current, Some(want));
    }
    run_until(&mut h, "the last slide on the outputs", |a| {
        a.on_air.page_now() == Some(4)
    });
    // The other way round: the slide on air stays the same one.
    h.state_mut().show.slides[0].skip = true;
    let ctx = h.ctx.clone();
    h.state_mut().rearrange(&[1, 0], &ctx);
    run_until(&mut h, "the new order", |a| a.slides.len() == 5);
    assert_eq!(h.state().player.current, Some(1));
    assert_eq!(h.state().slides[1].number, 2);
    assert!(h.state().show.slides[2].skip, "settings go along");
    // GO passes the skipped one by.
    h.key_press(Key::Space);
    h.run_steps(2);
    assert_eq!(h.state().player.current, Some(3));
    h.key_press(Key::ArrowLeft);
    h.run_steps(2);
    assert_eq!(h.state().player.current, Some(1));
    // Not out of the show while it is on air.
    h.state_mut().rearrange(&[1], &ctx);
    assert_eq!(h.state().show.more.len(), 1);
    // And as saved.
    h.state_mut().save_now();
    let file = h.state().show_file.clone().expect("show file");
    let text = std::fs::read_to_string(&file).expect("read");
    assert!(
        text.contains("\"presentation\": \"second talk.pdf\""),
        "{text}"
    );
    let back = crate::show::Show::load(&file).expect("load");
    assert_eq!(back.files(), h.state().show.files());
    drop(h);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_missing_presentation_keeps_its_place() {
    let (dir, mut h) = two("missing");
    h.state_mut().show.slides[4].tc = "00:00:05:00".into();
    h.state_mut().save_now();
    let file = h.state().show_file.clone().expect("show file");
    std::fs::remove_file(dir.join("second talk.pdf")).expect("remove");
    let ctx = h.ctx.clone();
    h.state_mut().open(&file, &ctx);
    run_until(&mut h, "the show", |a| a.slides.len() == 5);
    assert!(h.state().load_error.is_some());
    assert_eq!(h.state().show.slides[4].tc, "00:00:05:00");
    // It is black, and GO goes on.
    h.state_mut().goto(Some(3));
    run_until(&mut h, "a black slide", |a| a.on_air.page_now() == Some(3));
    shots().take(&mut h, "51-missing-presentation");
    drop(h);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn slides_are_found_and_jumped_to() {
    let (dir, mut h) = two("finding");
    h.key_press(Key::Num5);
    h.run_steps(2);
    assert_eq!(h.state().player.current, None, "only typed yet");
    shots().take(&mut h, "52-number");
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert_eq!(h.state().player.current, Some(4));
    h.key_press(Key::Num9);
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert_eq!(h.state().player.current, Some(4), "there is no slide 9");
    h.key_press(Key::Num2);
    h.key_press(Key::Escape);
    h.key_press(Key::Home);
    h.run_steps(2);
    assert_eq!(h.state().player.current, Some(0));
    // The search.
    h.state_mut().slides[3].text = "Quarterly figures".into();
    h.state_mut().find = "figures quart".into();
    let hits: Vec<usize> = (0..5).filter(|i| h.state().found(*i)).collect();
    assert_eq!(hits, [3]);
    h.run_steps(2);
    shots().take(&mut h, "53-search");
    drop(h);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_moved_slide_moves_in_the_show() {
    let (dir, mut h) = two("moving");
    h.state_mut().goto(Some(2));
    h.state_mut().show.slides[2].tc = "00:00:09:00".into();
    h.state_mut().selected = Some(2);
    // A PDF can't be written: the order is the show's.
    h.state_mut().move_slide(2, 0);
    h.run_steps(3);
    assert_eq!(h.state().player.current, Some(0));
    assert_eq!(h.state().show.slides[0].tc, "00:00:09:00");
    assert_eq!(h.state().show.play.order, [2, 0, 1]);
    // Not into the other presentation.
    h.state_mut().move_slide(0, 5);
    assert_eq!(h.state().show.play.order, [0, 1, 2]);
    h.state_mut().move_slide(2, 0);
    h.state_mut().save_now();
    let file = h.state().show_file.clone().expect("show file");
    let ctx = h.ctx.clone();
    h.state_mut().open(&file, &ctx);
    run_until(&mut h, "the show", |a| a.slides.len() == 5);
    assert_eq!(h.state().first_page, [2, 0, 1, 3, 4]);
    assert_eq!(h.state().show.slides[0].tc, "00:00:09:00");
    // With the mouse: the first row below the second.
    run_until(&mut h, "small pictures", |a| a.thumbs.len() == 5);
    let row = |n: usize| egui::pos2(100.0, 160.0 + 70.0 * n as f32);
    let (a, b) = (row(0), row(2));
    h.event(egui::Event::PointerMoved(a));
    h.event(egui::Event::PointerButton {
        pos: a,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(1);
    for k in 1..=6 {
        h.event(egui::Event::PointerMoved(a + (b - a) * (k as f32 / 6.0)));
        h.run_steps(1);
    }
    assert!(h.state().sort.drag.is_some(), "being dragged");
    shots().take(&mut h, "54-dragging");
    h.event(egui::Event::PointerButton {
        pos: b,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(3);
    assert_ne!(h.state().show.play.order, [2, 0, 1]);
    drop(h);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_moved_slide_moves_in_the_powerpoint_file() {
    if crate::office::find().is_none() {
        eprintln!("no LibreOffice: skipped");
        return;
    }
    let dir = temp_dir("moving-pptx");
    let file = dir.join("talk.pptx");
    std::fs::copy("testdata/motion.pptx", &file).expect("copy");
    let mut h = harness_for(file.clone());
    run_until(&mut h, "the slides", |a| a.deck.is_some());
    h.state_mut().set_live(false);
    let words = |a: &App| -> Vec<String> { a.slides.iter().map(|s| s.text.clone()).collect() };
    let mut want = words(h.state());
    let n = want.len();
    assert!(n >= 3);
    let first = want.remove(0);
    want.insert(1, first);
    h.state_mut().move_slide(0, 2);
    assert_eq!(words(h.state()), want, "at once");
    run_until(&mut h, "the file written and read again", |a| {
        !a.sorting() && a.loading.is_none()
    });
    assert_eq!(h.state().file_warning, None);
    assert_eq!(words(h.state()), want);
    assert!(!h.state().changed_on_disk);
    let info = crate::pptx::read(&file).expect("read");
    let now: Vec<String> = info.visible().iter().map(|s| s.text.clone()).collect();
    assert_eq!(now, want);
    let kept = std::fs::read_dir(dir.join("Backups")).expect("backups");
    assert_eq!(kept.count(), 1);
    // Closing right after a move still writes it, without another backup.
    h.state_mut().move_slide(0, 2);
    let want = words(h.state());
    h.state_mut().save_now();
    let info = crate::pptx::read(&file).expect("read");
    let now: Vec<String> = info.visible().iter().map(|s| s.text.clone()).collect();
    assert_eq!(now, want);
    let kept = std::fs::read_dir(dir.join("Backups")).expect("backups");
    assert_eq!(kept.count(), 1);
    drop(h);
    let _ = std::fs::remove_dir_all(dir);
}

/// A picture file of one colour.
fn picture(dir: &Path, name: &str, w: u32, h: u32, c: [u8; 4]) -> PathBuf {
    let f = dir.join(name);
    image::RgbaImage::from_pixel(w, h, image::Rgba(c))
        .save(&f)
        .expect("write picture");
    f
}

#[test]
fn the_pause_picture_covers_the_show_and_goes_again() {
    let (dir, mut h) = two("pausepic");
    // Without a picture nothing happens.
    h.key_press(Key::H);
    h.run_steps(3);
    assert!(!h.state().graphics.pause.on);
    let pic = picture(&dir, "we are back soon.png", 640, 360, [20, 90, 160, 255]);
    h.state_mut().show.graphics.pause = pic;
    h.key_press(Key::Space);
    h.run_steps(2);
    h.state_mut().set_live(true);
    h.key_press(Key::H);
    run_until(&mut h, "the pause picture", |a| {
        a.graphics.pause.level() >= 1.0 && a.graphics.over().len() == 1
    });
    shots().take(&mut h, "61-pause-picture");
    // GO works behind it.
    h.key_press(Key::Space);
    h.run_steps(2);
    assert_eq!(h.state().player.current, Some(1));
    assert!(h.state().graphics.pause.on);
    let off = crate::osc::GraphicsCmd::Pause(Some(false));
    h.state_mut().command(crate::osc::Command::Graphics(off));
    run_until(&mut h, "the slides again", |a| a.graphics.over().is_empty());
    assert_eq!(h.state().player.current, Some(1));
    // In the show file by its name only: the folder can move.
    h.state_mut().save_now();
    let file = h.state().show_file.clone().expect("show file");
    let text = std::fs::read_to_string(&file).expect("read");
    assert!(
        text.contains("\"pause\": \"we are back soon.png\""),
        "{text}"
    );
    drop(h);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn timed_slides_go_on_and_round_until_go() {
    use crate::show::Auto;
    let (dir, mut h) = two("timed");
    for i in 0..3 {
        h.state_mut().show.slides[i].auto = Auto::After(0.5);
    }
    h.state_mut().show.slides[1].skip = true;
    h.state_mut().show.play.looped = true;
    h.key_press(Key::Space);
    h.run_steps(2);
    assert_eq!(h.state().player.current, Some(0));
    assert!(h.state().auto_left().is_some());
    shots().take(&mut h, "62-timed");
    run_until(&mut h, "the third slide", |a| a.player.current == Some(2));
    run_until(&mut h, "the first again", |a| a.player.current == Some(0));
    // Stopped, and during a blackout, it stays.
    h.state_mut().auto.on = false;
    wait(&mut h, 700);
    assert_eq!(h.state().player.current, Some(0));
    h.state_mut().auto.on = true;
    h.state_mut().player.set_blackout(true);
    wait(&mut h, 700);
    assert_eq!(h.state().player.current, Some(0));
    h.state_mut().player.set_blackout(false);
    run_until(&mut h, "the third again", |a| a.player.current == Some(2));
    // GO leaves the loop.
    h.key_press(Key::Space);
    h.run_steps(2);
    assert_eq!(h.state().player.current, Some(3));
    wait(&mut h, 700);
    assert_eq!(h.state().player.current, Some(3), "not timed: waits for GO");
    drop(h);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn names_logo_and_clock_over_the_slides() {
    use crate::show::TitleCfg;
    let (dir, mut h) = two("graphics");
    let logo = picture(&dir, "logo.png", 200, 100, [255, 80, 40, 200]);
    {
        let g = &mut h.state_mut().show.graphics;
        g.titles = vec![
            TitleCfg {
                name: "Änne Groß".into(),
                role: "Project lead".into(),
            },
            TitleCfg {
                name: "Bo Example".into(),
                role: String::new(),
            },
        ];
        g.logo.file = logo;
        g.logo.on = true;
        g.clock.on = true;
        g.clock.countdown = true;
    }
    h.key_press(Key::Space);
    h.state_mut().set_live(true);
    let send = |h: &mut Harness<'_, App>, a: &str, v: &str| {
        let c = crate::web::command_for(a, v).expect("command");
        h.state_mut().command(c);
    };
    send(&mut h, "title", "1");
    run_until(&mut h, "three pictures", |a| a.graphics.over().len() == 3);
    run_until(&mut h, "all of them there", |a| !a.graphics.moving());
    shots().take(&mut h, "63-graphics");
    // The next name takes the place of the first one.
    send(&mut h, "title", "2");
    run_until(&mut h, "one name", |a| {
        a.graphics.over().len() == 3 && !a.graphics.moving()
    });
    assert_eq!(
        h.state().title_shown().map(|t| t.name.as_str()),
        Some("Bo Example")
    );
    // Gone by itself.
    h.state_mut().show.graphics.look.secs = 0.2;
    run_until(&mut h, "no name", |a| a.graphics.over().len() == 2);
    send(&mut h, "title", "9");
    h.run_steps(2);
    assert!(h.state().title_shown().is_none());
    // Settings, also in a small window.
    h.state_mut().set_live(false);
    h.state_mut().settings_open = true;
    h.state_mut().settings_tab = super::super::SettingsTab::Graphics;
    h.run_steps(4);
    shots().take(&mut h, "64-settings-graphics");
    h.state_mut().show.output.display = Some(0);
    h.state_mut().settings_tab = super::super::SettingsTab::Picture;
    h.run_steps(4);
    shots().take(&mut h, "65-settings-picture");
    h.state_mut().settings_open = false;
    h.state_mut().show.output.display = None;
    h.set_size(egui::vec2(980.0, 640.0));
    h.run_steps(4);
    shots().take(&mut h, "66-small");
    drop(h);
    let _ = std::fs::remove_dir_all(dir);
}

/// The test picture pulled into shape, as on a display.
#[test]
fn a_fitted_picture_is_painted() {
    let mut b = Harness::builder().with_size([960.0, 540.0]);
    if std::env::var_os("LANTERN_SHOTS").is_some() {
        b = b.wgpu();
    }
    let a = crate::show::Adjust {
        corners: [[0.1, 0.05], [0.95, 0.15], [0.9, 0.9], [0.02, 1.0]],
        crop: [0.0, 0.1, 0.0, 0.0],
        brightness: 0.8,
        ..Default::default()
    };
    let mut h = b.build_ui(move |ui| {
        let rect = ui.ctx().content_rect();
        crate::adjust::painted(ui.ctx(), rect, Some(&a), |p| {
            p.rect_filled(rect, 0.0, egui::Color32::from_rgb(200, 60, 40));
            let mid = egui::Rect::from_center_size(rect.center(), rect.size() / 2.0);
            p.rect_filled(mid, 0.0, egui::Color32::WHITE);
        });
    });
    h.run_steps(2);
    if let Some(d) = std::env::var_os("LANTERN_SHOTS") {
        let img = h.render().expect("render");
        // Outside the corners black, inside the picture.
        assert_eq!(img.get_pixel(10, 10).0[..3], [0, 0, 0]);
        assert!(img.get_pixel(480, 270).0[0] > 150);
        let _ = img.save(PathBuf::from(d).join("67-fitted.png"));
    }
}

/// Motion paths, emphasis, and what runs by itself when the slide comes: each begins as the
/// picture before and ends as the page after.
#[test]
fn shapes_move_and_change_on_the_slide() {
    if crate::office::find().is_none() {
        eprintln!("skipped: needs LibreOffice");
        return;
    }
    let dir = temp_dir("acts");
    let file = dir.join("acts.pptx");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/acts.pptx"),
        &file,
    )
    .expect("copy pptx");
    let mut h = harness_for(file);
    h.state_mut().settings.live = false;
    run_until(&mut h, "the slides", |a| {
        a.slides.len() == 3 && a.loading.is_none() && a.deck.is_some()
    });
    let a = h.state();
    assert_eq!((a.steps_of(1), a.clicks_of(1)), (5, 4));
    assert!(a.slides[1].builds.iter().all(|b| b.plan.is_some()));
    // Drawn ahead while the slide before is on: it begins at once.
    h.state_mut().go();
    run_until(&mut h, "the pictures for the next slide", |a| {
        let (_, later) = a.motions_ahead();
        [a.page_at(1, 0), a.page_at(1, 1)]
            .iter()
            .chain(&later.pages)
            .all(|p| a.fulls.contains_key(p))
            && later.shapes.iter().all(|p| a.shapes.contains_key(p))
            && a.live_page() == a.on_air.page_now()
    });
    h.state_mut().go();
    let start = Instant::now();
    while h.state().on_air.motion.is_none() || h.state().player.step == 0 {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "begins by itself"
        );
        h.step();
    }
    let names = ["self", "path", "grow", "color", "back"];
    for (n, name) in names.iter().enumerate() {
        if n > 0 {
            run_until(&mut h, "the pictures for the next GO", |a| {
                let (next, _) = a.motions_ahead();
                a.cue_page(a.next_cue())
                    .is_some_and(|p| a.fulls.contains_key(&p))
                    && next.pages.iter().all(|p| a.fulls.contains_key(p))
                    && next.shapes.iter().all(|p| a.shapes.contains_key(p))
                    && a.live_page() == a.on_air.page_now()
            });
            h.state_mut().go();
            h.run_steps(1);
        }
        assert_eq!(h.state().click_now(), n);
        assert!(h.state().on_air.motion.is_some(), "{name}: a motion");
        let before = h.state().on_air.prev.clone().expect("the page before");
        let after = h.state().on_air.cur.clone().expect("the page after");
        let first = hold(&mut h, 0.0);
        for at in [0.3, 0.6] {
            let img = hold(&mut h, at);
            save(&shots(), &img, &format!("70-{n}-{name}-{at}"));
        }
        let last = hold(&mut h, 0.9999);
        save(&shots(), &last, &format!("70-{n}-{name}-end"));
        save(&shots(), &after.image, &format!("70-{n}-{name}-page"));
        let (a, b) = (apart(&first, &before.image), apart(&last, &after.image));
        assert!(a < 1.0 && b < 1.0, "{name}: {a} {b}");
        h.state_mut().on_air.since = None;
    }
    // GO− steps back through the clicks, not into what ran by itself.
    for want in [3, 2, 1, 0] {
        h.state_mut().back();
        h.run_steps(1);
        assert_eq!(h.state().click_now(), want);
    }
    h.state_mut().back();
    h.run_steps(1);
    assert_eq!(h.state().player.current, Some(0));
    drop(h);
    let _ = std::fs::remove_dir_all(dir);
}

/// See-through shapes, bold and underlined text, and what moves without end: it goes on after
/// the click, keeps its beat with the next one, and stops where it is when the slide goes.
#[test]
fn shapes_see_through_other_letters_and_endless() {
    if crate::office::find().is_none() {
        eprintln!("skipped: needs LibreOffice");
        return;
    }
    let dir = temp_dir("looks");
    let shots = shots();
    let file = dir.join("looks.pptx");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/looks.pptx"),
        &file,
    )
    .expect("copy pptx");
    let mut h = harness_for(file);
    h.state_mut().settings.live = false;
    run_until(&mut h, "the slides", |a| {
        a.slides.len() == 3 && a.loading.is_none() && a.deck.is_some()
    });
    assert_eq!((h.state().steps_of(1), h.state().clicks_of(1)), (6, 5));
    let ready = |a: &App| {
        let (next, _) = a.motions_ahead();
        a.cue_page(a.next_cue())
            .is_some_and(|p| a.fulls.contains_key(&p))
            && next.pages.iter().all(|p| a.fulls.contains_key(p))
            && next.shapes.iter().all(|p| a.shapes.contains_key(p))
            && a.live_page() == a.on_air.page_now()
    };
    h.state_mut().go();
    run_until(&mut h, "the next slide", ready);
    h.state_mut().go();
    run_until(&mut h, "it begins by itself and goes on", |a| {
        a.player.step == 1 && a.on_air.endless() && a.on_air.mix() >= 1.0
    });
    // Without the star, which turns all the time.
    let still = |img: &crate::deck::Image| {
        let mut img = img.clone();
        let px = std::sync::Arc::make_mut(&mut img.rgba);
        for (i, p) in px.chunks_exact_mut(4).enumerate() {
            let (x, y) = (i as u32 % img.w, i as u32 / img.w);
            if x * 10 > img.w * 7 && y * 2 < img.h {
                p.fill(0);
            }
        }
        img
    };
    let color = |img: &crate::deck::Image, x: f32, y: f32| {
        let i = (y * img.h as f32) as usize * img.w as usize + (x * img.w as f32) as usize;
        [0, 1, 2].map(|c| i32::from(img.rgba[i * 4 + c]))
    };
    let names = ["veil", "letters", "late", "flash", "whole"];
    for (n, name) in names.iter().enumerate() {
        run_until(&mut h, "the pictures for the next GO", ready);
        let star = h.state().on_air.runs(1, Instant::now());
        h.state_mut().go();
        h.run_steps(1);
        assert_eq!(h.state().click_now(), n + 1);
        let m = h.state().on_air.motion.clone().expect("a motion");
        assert!(m.motion.endless, "{name}: the star goes on");
        let crate::motion::Kind::Build { movers, .. } = &m.motion.kind else {
            panic!("{name}: a build");
        };
        let turns = movers.iter().flat_map(|m| &m.acts).find(|a| a.from == 1);
        let since = -turns.expect("the star").start;
        assert!(
            (star..star + 5.0).contains(&since),
            "{name}: {star} {since}"
        );
        let before = h.state().on_air.prev.clone().expect("the page before");
        let after = h.state().on_air.cur.clone().expect("the page after");
        let first = hold(&mut h, 0.0);
        for at in [0.3, 0.5, 0.8] {
            let img = hold(&mut h, at);
            save(&shots, &img, &format!("71-{n}-{name}-{at}"));
        }
        let last = hold(&mut h, 0.99999);
        save(&shots, &last, &format!("71-{n}-{name}-end"));
        save(&shots, &after.image, &format!("71-{n}-{name}-page"));
        // The ball beats without end in the fourth.
        let (a, b) = (
            apart(&still(&first), &still(&before.image)),
            apart(&still(&last), &still(&after.image)),
        );
        assert!(a < 1.0 && (b < 1.0 || *name == "flash"), "{name}: {a} {b}");
        if *name == "veil" {
            // Where it lies on the blue slide, and on the ball below it.
            let (page, was) = (&after.image, &before.image);
            for (x, y, below) in [(0.45, 0.25, (0.6, 0.5)), (0.17, 0.25, (0.12, 0.25))] {
                let (new, old) = (color(page, x, y), color(was, x, y));
                let back = color(was, below.0, below.1);
                for c in 0..3 {
                    let want = (old[c] + back[c]) / 2;
                    assert!((new[c] - want).abs() < 4, "{new:?} {old:?} {back:?}");
                }
            }
        }
        // On and on: another picture later, and no longer the one of the page.
        let (x, y) = (hold(&mut h, 40.0), hold(&mut h, 41.3));
        assert!(apart(&x, &y) > 0.05, "{name} goes on");
        let a = &mut h.state_mut().on_air;
        a.fade = m.motion.len;
        a.since = Instant::now().checked_sub(Duration::from_secs(20));
        h.run_steps(2);
        assert!(h.state().on_air.endless() && !h.state().on_air.moving());
    }
    // Back: it comes without a motion, and what is without end begins again.
    h.state_mut().back();
    run_until(&mut h, "it moves again", |a| {
        a.player.step == 5 && a.on_air.endless()
    });
    // The next slide: the picture goes as it is at that moment.
    h.state_mut().goto(Some(2));
    run_until(&mut h, "the last slide", |a| {
        a.live_page() == a.on_air.page_now()
    });
    assert!(!h.state().on_air.endless());
    assert!(h.state().endless_now().is_none());
    drop(h);
    let _ = std::fs::remove_dir_all(dir);
}

/// A newer version of a presentation takes its place; the show stays as it is.
#[test]
fn a_presentation_is_replaced_by_a_newer_version() {
    let (dir, mut h) = two("replace");
    let ctx = h.ctx.clone();
    let set = |a: &mut App, i: usize, tc: &str| {
        a.show.slides[i].trigger = crate::show::Trigger::Timecode;
        a.show.slides[i].tc = tc.into();
    };
    set(h.state_mut(), 1, "00:00:01:00");
    set(h.state_mut(), 4, "00:00:05:00");
    h.state_mut().goto(Some(1));
    let before = h.state().show.clone();

    // One that can't be read: everything stays.
    let broken = dir.join("broken.pdf");
    std::fs::write(&broken, b"no pdf").expect("write");
    h.state_mut().replace_presentation(1, &broken, &ctx);
    assert_eq!(h.state().show, before, "not before it is read");
    run_until(&mut h, "the refusal", |a| a.loading.is_none());
    assert_eq!(h.state().show, before);
    assert_eq!(h.state().slides.len(), 5);
    let told = h.state_mut().file_warning.take().expect("told");
    assert!(told.contains("broken.pdf"), "{told}");
    assert!(broken.exists(), "the user's own file");

    // A newer version with one more slide.
    let newer = dir.join("second talk v2.pdf");
    std::fs::write(&newer, pdf(3)).expect("write");
    h.state_mut().replace_presentation(1, &newer, &ctx);
    run_until(&mut h, "the newer version", |a| a.slides.len() == 6);
    let a = h.state();
    assert_eq!(a.show.files(), [dir.join("show.pdf"), newer]);
    assert_eq!(a.show.slides[1].tc, "00:00:01:00");
    assert_eq!(a.show.slides[4].tc, "00:00:05:00");
    assert_eq!(a.player.current, Some(1));
    let note = a.message.as_ref().map(|m| m.0.clone()).unwrap_or_default();
    assert!(note.contains("3 slides, 1 new"), "{note}");
    assert!(dir.join("second talk.pdf").exists(), "kept");
    assert_eq!(a.file_warning, None);

    // A shorter one: the lost keyframe is named.
    let short = dir.join("short.pdf");
    std::fs::write(&short, pdf(1)).expect("write");
    h.state_mut().replace_presentation(1, &short, &ctx);
    run_until(&mut h, "the short one", |a| a.slides.len() == 4);
    let told = h.state().file_warning.clone().expect("told");
    assert!(told.contains("00:00:05:00"), "{told}");
    h.run_steps(3);
    shots().take(&mut h, "56-replaced");

    // Not in Live.
    h.state_mut().set_live(true);
    h.state_mut()
        .replace_presentation(1, &dir.join("second talk.pdf"), &ctx);
    assert!(h.state().loading.is_none());
    drop(h);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_only_presentation_is_replaced_from_below_the_list() {
    let top = temp_dir("replace-one");
    // A show folder: the new file is copied into it.
    let dir = top.join("show");
    std::fs::create_dir_all(&dir).expect("folder");
    let mut h = show_of(&dir, 3);
    h.run_steps(3);
    assert!(h.query_by_label("Replace presentation").is_some());
    shots().take(&mut h, "57-replace-button");
    let ctx = h.ctx.clone();
    let newer = top.join("show.pdf");
    std::fs::write(&newer, pdf(4)).expect("write");
    h.state_mut().replace_presentation(0, &newer, &ctx);
    run_until(&mut h, "the newer version", |a| a.slides.len() == 4);
    assert_eq!(h.state().show.presentation, dir.join("show 2.pdf"));
    assert!(dir.join("show.pdf").exists());
    // Broken: its copy does not stay behind.
    let broken = top.join("broken.pdf");
    std::fs::write(&broken, b"no pdf").expect("write");
    h.state_mut().replace_presentation(0, &broken, &ctx);
    run_until(&mut h, "the refusal", |a| a.loading.is_none());
    assert_eq!(h.state().show.presentation, dir.join("show 2.pdf"));
    assert!(broken.exists() && !dir.join("broken.pdf").exists());
    assert_eq!(h.state().slides.len(), 4);
    h.state_mut().save_now();
    let file = h.state().show_file.clone().expect("show file");
    let back = crate::show::Show::load(&file).expect("load");
    assert_eq!(back.presentation, dir.join("show 2.pdf"));
    h.state_mut().set_live(true);
    h.run_steps(3);
    assert!(h.query_by_label("Replace presentation").is_none());
    drop(h);
    let _ = std::fs::remove_dir_all(top);
}

/// In Live one click on the clock button is not enough to put it on the outputs.
#[test]
fn the_clock_needs_two_clicks_in_live() {
    let dir = temp_dir("clock-live");
    let mut h = show_of(&dir, 2);
    h.run_steps(3);
    h.get_by_label("Clock").click();
    h.run_steps(2);
    assert!(h.state().show.graphics.clock.on, "Edit: one click");
    h.state_mut().set_live(true);
    h.run_steps(2);
    h.get_by_label("Clock").click();
    h.run_steps(2);
    assert!(!h.state().show.graphics.clock.on, "off: one click");
    h.get_by_label("Clock").click();
    h.run_steps(2);
    let again = "Click again: clock on the outputs";
    h.get_by_label(again).click();
    h.run_steps(2);
    assert!(!h.state().show.graphics.clock.on, "a hasty double click");
    shots().take(&mut h, "58-clock-asks");
    wait(&mut h, 450);
    h.get_by_label(again).click();
    h.run_steps(2);
    assert!(h.state().show.graphics.clock.on);
    // Asked and left alone: back to the start.
    h.get_by_label("Clock").click();
    h.run_steps(2);
    h.get_by_label("Clock").click();
    h.run_steps(2);
    wait(&mut h, 4_200);
    assert!(h.query_by_label(again).is_none());
    assert!(!h.state().show.graphics.clock.on);
    drop(h);
    let _ = std::fs::remove_dir_all(dir);
}
