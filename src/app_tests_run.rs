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
