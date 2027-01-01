//! Finding, skipping and moving slides: the search above the list, a slide number typed on the
//! keyboard, and another order – shown at once, then written into the presentation.

use super::*;
use crate::reorder;

/// The file's date after writing.
type Written = Result<Option<SystemTime>, String>;

/// A new order on its way into the file.
#[derive(Default)]
pub(super) struct Sort {
    /// Presentations with a new order, since when.
    waiting: Option<(usize, Instant)>,
    writing: Option<(PathBuf, Receiver<Written>)>,
    /// Written: read it again (transitions between other neighbours).
    reload: Option<Instant>,
    /// Files as Lantern left them: no backup of those again, and no "has changed".
    wrote: HashMap<PathBuf, SystemTime>,
    /// The row being dragged.
    pub drag: Option<usize>,
}

/// Moves are collected this long before the file is written.
const SETTLE: Duration = Duration::from_millis(700);
/// And after the last one this long until it is read again.
const REREAD: Duration = Duration::from_millis(1500);
/// A number typed is forgotten after this long.
const TYPED: Duration = Duration::from_secs(8);

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

impl App {
    /// A new order is not in the file yet, or the file was not read again since.
    pub(super) fn sorting(&self) -> bool {
        self.sort.waiting.is_some() || self.sort.writing.is_some() || self.sort.reload.is_some()
    }

    /// Move a slide in front of another one (`to`: its place in the list as it is now, the
    /// number of slides for the end). It stays in its presentation.
    pub(super) fn move_slide(&mut self, from: usize, to: usize) {
        let part = self.part_of(from);
        let own: Vec<usize> = (0..self.slides.len())
            .filter(|i| self.slides[*i].part == part)
            .collect();
        let (Some(first), Some(last)) = (own.first().copied(), own.last().copied()) else {
            return;
        };
        let to = to.clamp(first, last + 1);
        if from >= self.slides.len() || to == from || to == from + 1 {
            return;
        }
        if self.live() {
            self.locked();
            return;
        }
        if self.replacing.is_some() {
            self.note("A presentation is being replaced – one moment");
            return;
        }
        let files = self.show.files();
        let Some(file) = files.get(part) else { return };
        if !self.loaded.iter().any(|l| l.file == *file) {
            return;
        }
        if self.changed_on_disk {
            self.note("The presentation has changed – reload it first");
            return;
        }
        let into_file = reorder::can_write(file);
        if into_file {
            if let Some(b) = reorder::busy(file) {
                self.file_warning = Some(b);
                return;
            }
        }
        let mut order: Vec<usize> = (0..self.slides.len()).collect();
        order.remove(from);
        order.insert(if to > from { to - 1 } else { to }, from);
        self.put_in_order(&order);
        if into_file {
            // What is being read has the order from before.
            self.loading = None;
            self.sort.reload = None;
            self.sort.waiting = Some((part, Instant::now()));
        } else {
            let pages = self.slides.iter().filter(|s| s.part == part);
            let pages = pages.map(|s| s.number.saturating_sub(1)).collect();
            if let Some(p) = self.show.part_mut(part) {
                p.order = pages;
            }
        }
    }

    /// `order`: which slide comes at each place.
    fn put_in_order(&mut self, order: &[usize]) {
        let mut place = vec![0; order.len()];
        for (now, was) in order.iter().enumerate() {
            place[*was] = now;
        }
        self.slides = order.iter().map(|i| self.slides[*i].clone()).collect();
        self.first_page = order.iter().map(|i| self.first_page[*i]).collect();
        self.show.slides = order
            .iter()
            .map(|i| self.show.slides.get(*i).cloned().unwrap_or_default())
            .collect();
        // Morph moves from the slide before: another one now has no plan until it is read again.
        for i in 0..order.len() {
            let before = i.checked_sub(1).map(|b| order[b]);
            if before != order[i].checked_sub(1) {
                self.slides[i].morph = None;
            }
        }
        self.clips = std::mem::take(&mut self.clips)
            .into_iter()
            .filter_map(|(i, c)| Some((*place.get(i)?, c)))
            .collect();
        if let Some(v) = &mut self.video {
            v.slide = place.get(v.slide).copied().unwrap_or(v.slide);
        }
        let to = |i: usize| place.get(i).copied();
        self.player.previous = self.player.previous.and_then(to);
        self.player.current = self.player.current.and_then(to);
        self.selected = self.selected.and_then(to);
        self.slides_moved();
    }

    /// The numbers the slides of a presentation have in its file, in the new order; from now
    /// on they are numbered as they will be there.
    fn take_numbers(&mut self, part: usize) -> Vec<usize> {
        let numbers: Vec<usize> = self
            .slides
            .iter()
            .filter(|s| s.part == part)
            .map(|s| s.number)
            .collect();
        let mut sorted = numbers.clone();
        sorted.sort_unstable();
        let own = self.slides.iter_mut().filter(|s| s.part == part);
        for (s, n) in own.zip(sorted) {
            s.number = n;
        }
        numbers
    }

    fn start_writing(&mut self, part: usize) {
        let Some(file) = self.show.files().get(part).cloned() else {
            return;
        };
        let numbers = self.take_numbers(part);
        let backup = self.sort.wrote.get(&file).copied() != mtime(&file);
        let (tx, rx) = channel();
        let f = file.clone();
        std::thread::spawn(move || {
            let r = reorder::write(&f, &numbers, backup).map(|()| mtime(&f));
            let _ = tx.send(r);
        });
        self.sort.writing = Some((file, rx));
    }

    fn written(&mut self, file: PathBuf, r: Written) {
        match r {
            Ok(at) => {
                if let Some(t) = at {
                    self.sort.wrote.insert(file.clone(), t);
                }
                self.note(format!("New order saved in {}", file_name(&file)));
            }
            Err(e) => {
                // As it is in the file.
                self.file_warning = Some(e);
                self.sort.waiting = None;
            }
        }
        self.sort.reload = Some(Instant::now());
    }

    /// Every frame: write a new order when the moving has stopped, then read the file again.
    pub(super) fn update_sort(&mut self, ctx: &egui::Context) {
        let done = self.sort.writing.as_ref().map(|(_, rx)| rx.try_recv());
        match done {
            Some(Err(TryRecvError::Empty)) => return,
            Some(r) => {
                let r = r.unwrap_or_else(|_| Err("Writing the new order broke off.".into()));
                if let Some((f, _)) = self.sort.writing.take() {
                    self.written(f, r);
                }
            }
            None => {}
        }
        if let Some((part, at)) = self.sort.waiting {
            if at.elapsed() >= SETTLE {
                self.sort.waiting = None;
                self.start_writing(part);
            }
            return;
        }
        let video = self.video.as_ref().is_some_and(|v| v.playing.is_some());
        let quiet = !self.live() && !video && self.sort.drag.is_none() && !self.on_air.moving();
        if quiet && self.sort.reload.is_some_and(|t| t.elapsed() >= REREAD) {
            self.sort.reload = None;
            self.load(ctx);
        }
    }

    /// Another show or closing: the new order still goes into the file.
    pub(super) fn finish_sort(&mut self) {
        for _ in 0..2 {
            if let Some((f, rx)) = self.sort.writing.take() {
                let r = rx.recv_timeout(Duration::from_secs(60));
                let r = r.unwrap_or_else(|_| Err("Writing the new order broke off.".into()));
                self.written(f, r);
            }
            if let Some((part, _)) = self.sort.waiting.take() {
                self.start_writing(part);
            }
        }
        self.sort.reload = None;
    }

    // ---------------------------------------------------------------- skipping

    /// The slide GO brings after `slide`.
    pub(super) fn after(&self, slide: usize) -> Option<usize> {
        (slide + 1..self.slides.len()).find(|i| !self.skipped(*i))
    }

    pub(super) fn before(&self, slide: usize) -> Option<usize> {
        (0..slide.min(self.slides.len()))
            .rev()
            .find(|i| !self.skipped(*i))
    }

    // ---------------------------------------------------------------- finding

    /// The number typed, if it is still meant.
    fn typed(&self) -> Option<&str> {
        let (t, at) = self.typed.as_ref()?;
        (at.elapsed() < TYPED).then_some(t.as_str())
    }

    /// Digits, Enter and Esc for a slide number. True: the key was for the number.
    pub(super) fn number_keys(&mut self, ctx: &egui::Context) -> bool {
        const DIGITS: [Key; 10] = [
            Key::Num0,
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
            Key::Num7,
            Key::Num8,
            Key::Num9,
        ];
        let pressed: Vec<Key> = ctx.input(|i| {
            let fresh = |e: &egui::Event| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if !modifiers.command && !modifiers.ctrl && !modifiers.alt => Some(*key),
                _ => None,
            };
            i.events.iter().filter_map(fresh).collect()
        });
        let mut used = false;
        for k in pressed {
            if let Some(d) = DIGITS.iter().position(|x| *x == k) {
                let mut t = self.typed().unwrap_or_default().to_string();
                if t.len() < 4 && !(t.is_empty() && d == 0) {
                    t.push_str(&d.to_string());
                }
                self.typed = (!t.is_empty()).then(|| (t, Instant::now()));
                used = true;
                continue;
            }
            let Some(t) = self.typed().map(str::to_string) else {
                continue;
            };
            match k {
                Key::Enter => {
                    self.typed = None;
                    used = true;
                    match t.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) {
                        Some(i) if i < self.slides.len() => {
                            self.goto_by(Some(i), logui::Why::Jump);
                        }
                        _ => self.note(format!("There is no slide {t}")),
                    }
                }
                Key::Escape => {
                    self.typed = None;
                    used = true;
                }
                Key::Backspace => {
                    let mut t = t;
                    t.pop();
                    self.typed = (!t.is_empty()).then(|| (t, Instant::now()));
                    used = true;
                }
                // Any other key does what it always does.
                _ => self.typed = None,
            }
        }
        used
    }

    /// The number being typed, large over the window.
    pub(super) fn typed_window(&self, ctx: &egui::Context) {
        let Some(t) = self.typed() else { return };
        ctx.request_repaint_after(Duration::from_millis(250));
        let slide = t
            .parse::<usize>()
            .ok()
            .and_then(|n| self.slides.get(n.checked_sub(1)?));
        egui::Area::new(egui::Id::unique("typed"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_TOP, [0.0, 70.0])
            .interactable(false)
            .show(ctx, |ui| {
                Frame::popup(ui.style())
                    .fill(PANEL)
                    .stroke(Stroke::new(1.0, AMBER))
                    .inner_margin(Margin::symmetric(18, 12))
                    .show(ui, |ui| {
                        ui.set_max_width(360.0);
                        ui.label(
                            RichText::new(format!("Go to slide {t}"))
                                .size(24.0)
                                .color(ui_kit::c::TEXT_STRONG),
                        );
                        match slide {
                            Some(s) if !s.title.is_empty() => {
                                ui.add(egui::Label::new(&s.title).truncate());
                            }
                            Some(_) => {}
                            None => {
                                ui.label(RichText::new("There is no such slide").color(DANGER));
                            }
                        }
                        ui.label(
                            RichText::new("Enter shows it, Esc cancels")
                                .small()
                                .color(MUTED),
                        );
                    });
            });
    }

    /// Whether the slide fits what is typed into the search.
    pub(super) fn found(&self, slide: usize) -> bool {
        let q = self.find.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        let Some(s) = self.slides.get(slide) else {
            return false;
        };
        let all = [&s.title, &s.text, &s.notes].map(|t| t.to_lowercase());
        (slide + 1).to_string() == q
            || q.split_whitespace()
                .all(|w| all.iter().any(|t| t.contains(w)))
    }

    /// The search above the list. Returns the slide to show (Enter).
    pub(super) fn search_field(&mut self, ui: &mut egui::Ui) -> Option<usize> {
        let r = ui.add(
            egui::TextEdit::singleline(&mut self.find)
                .hint_text("Find a slide")
                .desired_width(f32::INFINITY)
                .margin(Margin::symmetric(8, 5)),
        );
        if std::mem::take(&mut self.find_focus) {
            r.request_focus();
        }
        let r = r.on_hover_text("Words in the title, text or notes. Enter shows the first one");
        let (enter, esc) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
        let mut go = None;
        if r.lost_focus() && enter && !self.find.trim().is_empty() {
            go = (0..self.slides.len()).find(|i| self.found(*i));
            if go.is_none() {
                self.note("No slide found");
            } else {
                self.find.clear();
            }
        }
        if r.lost_focus() && esc {
            self.find.clear();
        }
        ui.add_space(4.0);
        go
    }

    /// The row being dragged: a line where it goes, and there it goes when let go.
    pub(super) fn drag_row(&mut self, ui: &mut egui::Ui, rows: &[(usize, Rect)]) {
        let Some(from) = self.sort.drag else { return };
        let (down, at) = ui.input(|i| (i.pointer.primary_down(), i.pointer.interact_pos()));
        let part = self.part_of(from);
        let own = rows.iter().filter(|(i, _)| self.part_of(*i) == part);
        let own: Vec<_> = own.copied().collect();
        let (Some(at), Some(last)) = (at, own.last().copied()) else {
            self.sort.drag = None;
            return;
        };
        let to = own.iter().find(|(_, r)| at.y < r.center().y);
        let (to, y) = to.map_or((last.0 + 1, last.1.bottom() + 1.0), |(i, r)| {
            (*i, r.top() - 1.0)
        });
        let p = ui.painter();
        p.hline(last.1.x_range(), y, Stroke::new(3.0, AMBER));
        let g = p.layout_no_wrap(
            format!("Slide {}", from + 1),
            egui::FontId::proportional(14.0),
            ui_kit::c::INK,
        );
        let tag = Rect::from_min_size(at + Vec2::new(14.0, -4.0), g.size() + Vec2::new(16.0, 8.0));
        p.rect_filled(tag, 2.0, AMBER);
        p.galley(tag.min + Vec2::new(8.0, 4.0), g, ui_kit::c::INK);
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        // Near the edge of the list it scrolls along.
        let view = ui.clip_rect();
        if at.y < view.top() + 40.0 {
            ui.scroll_with_delta(Vec2::new(0.0, 12.0));
            ui.ctx().request_repaint();
        } else if at.y > view.bottom() - 40.0 {
            ui.scroll_with_delta(Vec2::new(0.0, -12.0));
            ui.ctx().request_repaint();
        }
        if !down {
            self.sort.drag = None;
            self.move_slide(from, to);
        }
    }

    /// In the slide settings: earlier, later, skip.
    pub(super) fn place_buttons(&mut self, ui: &mut egui::Ui, i: usize) {
        let same = |a: Option<usize>| a.filter(|a| *a < self.slides.len());
        let same = |a| same(a).is_some_and(|a| self.part_of(a) == self.part_of(i));
        let (up, down) = (same(i.checked_sub(1)), same(Some(i + 1)));
        let file = self.show.files().get(self.part_of(i)).cloned();
        let hint = if file.as_deref().is_some_and(reorder::can_write) {
            "Also in the presentation file. The file from before is kept in the folder Backups"
        } else {
            "Only in this show: this kind of file can't be written"
        };
        let mut to = None;
        ui.horizontal_wrapped(|ui| {
            let earlier = ui.add_enabled(up, button(Icon::Up, "Earlier").quiet().small());
            if earlier.on_hover_text(hint).clicked() {
                to = i.checked_sub(1);
            }
            let later = ui.add_enabled(down, button(Icon::Down, "Later").quiet().small());
            if later.on_hover_text(hint).clicked() {
                to = Some(i + 2);
            }
            if let Some(c) = self.show.slides.get_mut(i) {
                ui.checkbox(&mut c.skip, "Skip")
                    .on_hover_text("GO passes this slide by. A click still shows it");
            }
        });
        if let Some(to) = to {
            self.move_slide(i, to);
        }
    }
}
