//! The presentations of the show: loading them one after the other into one long list of
//! slides, noticing changes on the disk, and the list of presentations itself.

use super::*;
use crate::reel::Reel;
use crate::show::{Part, PartCfg, SlideCfg};

/// One presentation, read and ready to be drawn. Kept while its file stays as it is.
#[derive(Clone)]
pub(super) struct Loaded {
    pub file: PathBuf,
    pub mtime: Option<SystemTime>,
    pub info: Option<pptx::Info>,
    pub deck: Arc<Deck>,
    pub clips: Clips,
}

const REPLACE: &str = "Another file in its place, such as a newer version. Slides keep their \
                       timecode, transitions and other settings";

/// The files of the show and their dates.
pub(super) type Dates = Vec<(PathBuf, Option<SystemTime>)>;

/// What came of each presentation.
type Outcome = Vec<Result<Loaded, String>>;

pub(super) struct Loading {
    rx: Receiver<Outcome>,
    pub status: Arc<Mutex<String>>,
    pub started: Instant,
}

/// Another file for a presentation of the show. It takes the place once it could be read.
pub(super) struct Replacing {
    part: usize,
    file: PathBuf,
    /// Copied into the show folder for this: removed again if it can't be read.
    copied: bool,
}

fn has_ext(p: &Path, ext: &str) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// Read one presentation (takes long: not on the window's thread).
fn read(path: &Path, say: &dyn Fn(String), wake: &egui::Context) -> Result<Loaded, String> {
    let done = |info, deck, clips| Loaded {
        file: path.to_path_buf(),
        mtime: mtime(path),
        info,
        deck: Arc::new(deck),
        clips,
    };
    let bytes = |p: &Path| std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
    if crate::showfolder::is_picture(path) {
        let c = wake.clone();
        let deck = Deck::open_picture(&bytes(path)?, move || c.request_repaint())?;
        return Ok(done(None, deck, Vec::new()));
    }
    let open = |pdf: &Path, veils: builds::Veils| {
        let c = wake.clone();
        Deck::open_with(bytes(pdf)?, veils, move || c.request_repaint())
    };
    let none = builds::Veils::new;
    // The date before reading: a change while it is read is noticed.
    let at = mtime(path);
    let mut info = if has_ext(path, "pptx") {
        Some(pptx::read(path)?)
    } else {
        None
    };
    let mut made = None;
    if let Some(i) = info.as_mut() {
        if i.slides.iter().any(builds::needs_copy) {
            // Builds and motion: a copy with more slides goes to LibreOffice. If it can't do
            // that one: without what moves.
            made = match expanded(path, i, true, say, &open) {
                Some(Err(_)) if i.extra > 0 => expanded(path, i, false, say, &open),
                r => r,
            };
            if made.is_none() {
                i.planned(builds::Copy::default());
                for s in &mut i.slides {
                    s.builds.clear();
                }
            }
        }
    }
    let deck = match made {
        Some(d) => d?,
        None if has_ext(path, "pdf") => open(path, none())?,
        None => open(&office::to_pdf(path, say)?, none())?,
    };
    let clips = match &info {
        Some(i) => video::prepare_clips(path, i, say),
        None => Vec::new(),
    };
    Ok(Loaded {
        mtime: at,
        ..done(info, deck, clips)
    })
}

/// The presentation with a slide for each build step, and pages for what moves (`motion`).
/// None: no copy could be made.
fn expanded(
    path: &Path,
    info: &mut pptx::Info,
    motion: bool,
    say: &dyn Fn(String),
    open: &dyn Fn(&Path, builds::Veils) -> Result<Deck, String>,
) -> Option<Result<Deck, String>> {
    let f = office::fingerprint(path).ok()?;
    let copy = office::cache_dir().join("builds").join(format!("{f}.pptx"));
    let mut made = builds::expand(path, &copy, motion).ok()?;
    let veils = std::mem::take(&mut made.veils);
    info.planned(made);
    let deck = office::to_pdf(&copy, say).and_then(|p| open(&p, veils));
    let visible = info.slides.iter().filter(|s| !s.hidden);
    let pages = visible.map(|s| s.builds.len() + 1).sum::<usize>() + info.extra;
    Some(match deck {
        Ok(d) if motion && d.pages != pages => Err("pages are missing".into()),
        d => d,
    })
}

/// A slide, its first page and its video.
type Placed = (SlideInfo, usize, Option<Result<media::Clip, String>>);

/// The slides of one presentation.
struct Slides {
    list: Vec<Placed>,
    /// The first page after those of the slides.
    extra: usize,
    pages: usize,
}

fn slides_of(part: usize, l: &Loaded, play: &PartCfg) -> Slides {
    let pages = l.deck.pages;
    let mut slides = l.info.as_ref().map(|i| i.visible()).unwrap_or_default();
    let extra = l.info.as_ref().map_or(0, |i| i.extra);
    let total = |v: &[SlideInfo]| v.iter().map(|s| s.builds.len() + 1).sum::<usize>();
    let fits = total(&slides) + extra == pages && !slides.is_empty();
    if !fits && slides.len() == pages {
        // Not the expanded copy (no LibreOffice copy, an older cache): a page per slide.
        for s in &mut slides {
            s.builds.clear();
            s.morph = None;
        }
    } else if !fits {
        slides = (0..pages)
            .map(|i| SlideInfo {
                number: i + 1,
                ..SlideInfo::default()
            })
            .collect();
    }
    let mut at = 0;
    let mut list: Vec<_> = slides
        .into_iter()
        .enumerate()
        .map(|(i, mut s)| {
            s.part = part;
            let clip = s.video.as_ref().and_then(|_| {
                let c = l.clips.iter().find(|(n, _)| *n == i)?;
                Some(c.1.clone())
            });
            let first = at;
            at += s.builds.len() + 1;
            (s, first, clip)
        })
        .collect();
    // An order of its own, if it still fits the file.
    let mut sorted = play.order.clone();
    sorted.sort_unstable();
    if !sorted.is_empty() && sorted.iter().copied().eq(0..list.len()) {
        list = play
            .order
            .iter()
            .filter_map(|i| list.get(*i).cloned())
            .collect();
    }
    Slides {
        list,
        extra: at,
        pages,
    }
}

/// Black slides in place of a presentation that can't be opened: its settings stay.
fn missing(part: usize, show: &Show) -> Vec<SlideInfo> {
    let mut v: Vec<SlideInfo> = show
        .slides
        .iter()
        .filter(|s| s.part == part)
        .map(|s| SlideInfo {
            part,
            title: s.title.clone(),
            ..SlideInfo::default()
        })
        .collect();
    if v.is_empty() {
        v.push(SlideInfo {
            part,
            title: "Can't be opened".into(),
            ..SlideInfo::default()
        });
    }
    for (i, s) in v.iter_mut().enumerate() {
        s.number = i + 1;
    }
    v
}

impl App {
    /// (Re)load the presentations of the show in the background: those that are new or have
    /// changed on the disk.
    pub(super) fn load(&mut self, ctx: &egui::Context) {
        let files = self.files_to_read();
        self.mtime_rx = None;
        self.changed_on_disk = false;
        self.load_error = None;
        let status = Arc::new(Mutex::new("Reading the presentation…".to_string()));
        let (tx, rx) = channel();
        let (st, c) = (status.clone(), ctx.clone());
        let have = self.loaded.clone();
        std::thread::spawn(move || {
            let many = files.len() > 1;
            let mut out: Outcome = Vec::new();
            for f in &files {
                let known = have
                    .iter()
                    .chain(out.iter().flatten())
                    .find(|l| l.file == *f && l.mtime.is_some() && l.mtime == mtime(f));
                if let Some(l) = known {
                    let l = l.clone();
                    out.push(Ok(l));
                    continue;
                }
                let say = |s: String| {
                    if let Ok(mut g) = st.lock() {
                        *g = if many {
                            format!("{}: {s}", file_name(f))
                        } else {
                            s
                        };
                    }
                    c.request_repaint();
                };
                say("Reading the presentation…".into());
                out.push(
                    deck::guarded(|| Some(read(f, &say, &c))).unwrap_or_else(|| {
                        Err("The presentation is damaged and can't be read.".into())
                    }),
                );
            }
            let _ = tx.send(out);
            c.request_repaint();
        });
        self.loading = Some(Loading {
            rx,
            status,
            started: Instant::now(),
        });
    }

    /// The files of the show, with the one that is to replace another.
    fn files_to_read(&self) -> Vec<PathBuf> {
        let mut files = self.show.files();
        if let Some(r) = &self.replacing {
            if let Some(f) = files.get_mut(r.part) {
                f.clone_from(&r.file);
            }
        }
        files
    }

    /// The new file was read: it takes the place. It wasn't: all stays as it was. Gives the
    /// presentation that was replaced.
    fn finish_replacing(&mut self, outcome: &mut Outcome) -> Option<usize> {
        let r = self.replacing.take()?;
        let old = self.show.files().get(r.part).cloned()?;
        let new = outcome.get_mut(r.part)?;
        let Err(e) = new else {
            if old.extension() != r.file.extension() {
                // The order was for the pages of the other file.
                if let Some(p) = self.show.part_mut(r.part) {
                    p.order.clear();
                }
            }
            self.show.set_file(r.part, r.file);
            return Some(r.part);
        };
        self.file_warning = Some(format!(
            "{} can't be opened, {} stays in the show. {e}",
            file_name(&r.file),
            file_name(&old)
        ));
        if r.copied {
            let _ = std::fs::remove_file(&r.file);
        }
        *new = match self.loaded.iter().find(|l| l.file == old) {
            Some(l) => Ok(l.clone()),
            None => Err("The presentation can't be opened.".into()),
        };
        None
    }

    /// After a replacement: how many slides are new or gone, and which keyframes went with them.
    fn tell_replaced(&mut self, part: usize, before: &[SlideCfg], from: &[Option<usize>]) {
        let own = |i: &usize| self.slides[*i].part == part;
        let all = (0..self.slides.len()).filter(own).count();
        let new = (0..self.slides.len())
            .filter(own)
            .filter(|i| from.get(*i).is_none_or(Option::is_none))
            .count();
        let gone: Vec<(usize, &SlideCfg)> = before
            .iter()
            .enumerate()
            .filter(|(i, s)| s.part == part && !from.contains(&Some(*i)))
            .collect();
        let name = self.show.files().get(part).map(|f| file_name(f));
        let name = name.unwrap_or_default();
        let word = if all == 1 { "slide" } else { "slides" };
        let mut text = format!("{name} is in the show – {all} {word}");
        if new > 0 {
            text += &format!(", {new} new");
        }
        if !gone.is_empty() {
            text += &format!(", {} no longer there", gone.len());
        }
        let lost: Vec<String> = gone
            .iter()
            .filter(|(_, s)| s.trigger == Trigger::Timecode)
            .map(|(i, s)| match s.title.trim() {
                "" => format!("slide {} ({})", i + 1, s.tc),
                t => format!("slide {} {t} ({})", i + 1, s.tc),
            })
            .collect();
        if !lost.is_empty() {
            self.file_warning = Some(format!(
                "{name} no longer has these slides with a timecode: {}",
                lost.join(", ")
            ));
        }
        self.note(text);
    }

    /// Every frame: take over what was read.
    pub(super) fn look_at_loading(&mut self) {
        match self.loading.as_ref().map(|l| l.rx.try_recv()) {
            Some(Ok(r)) => self.finish_load(r),
            Some(Err(TryRecvError::Disconnected)) => {
                self.loading = None;
                self.load_error = Some("Reading the presentation broke off.".into());
            }
            _ => {}
        }
    }

    fn finish_load(&mut self, mut outcome: Outcome) {
        self.loading = None;
        let replaced = self.finish_replacing(&mut outcome);
        let before = replaced.map(|_| self.show.slides.clone());
        let files = self.show.files();
        let mut errors = Vec::new();
        let mut parts: Vec<Option<Loaded>> = Vec::new();
        for (f, r) in files.iter().zip(outcome) {
            parts.push(match r {
                Ok(l) => Some(l),
                Err(e) => {
                    errors.push(if files.len() > 1 {
                        format!("{}: {e}", file_name(f))
                    } else {
                        e
                    });
                    // What was read of it before goes on.
                    self.loaded.iter().find(|l| l.file == *f).cloned()
                }
            });
        }
        if !errors.is_empty() {
            self.load_error = Some(errors.join("\n"));
        }
        if parts.iter().all(Option::is_none) || (files.len() == 1 && !errors.is_empty()) {
            return;
        }
        let mut reel = Reel::default();
        let (mut slides, mut first, mut clips) = (Vec::new(), Vec::new(), HashMap::new());
        self.extras.clear();
        for (n, l) in parts.iter().enumerate() {
            match l {
                Some(l) => {
                    let play = self.show.part(n).cloned().unwrap_or_default();
                    let s = slides_of(n, l, &play);
                    let from = reel.push(Some(l.deck.clone()), s.pages);
                    self.extras.push(from + s.extra);
                    for (info, page, clip) in s.list {
                        if let Some(c) = clip {
                            clips.insert(slides.len(), c);
                        }
                        first.push(from + page);
                        slides.push(info);
                    }
                }
                None => {
                    let list = missing(n, &self.show);
                    let from = reel.push(None, list.len());
                    self.extras.push(from + list.len());
                    first.extend((0..list.len()).map(|i| from + i));
                    slides.extend(list);
                }
            }
        }
        self.slides = slides;
        self.first_page = first;
        self.clips = clips;
        self.loaded = parts.into_iter().flatten().collect();
        self.video = None;
        self.prev_video = None;
        let fresh = self.show.slides.is_empty();
        let from = self.show.match_slides(&self.slides);
        if fresh && self.saved.as_ref().is_some_and(|s| s.slides.is_empty()) {
            self.saved = Some(self.show.clone());
        }
        let tw = 320u32;
        // The list shows each slide finished.
        for s in 0..self.slides.len() {
            let th = (tw as f32 / reel.aspect(self.slides[s].part)).round() as u32;
            reel.thumb(self.full_page(s), tw, th);
        }
        self.thumbs.clear();
        self.fulls.clear();
        self.shapes.clear();
        self.deck = Some(reel);
        let shown = self.player.current;
        self.follow_slides(|c| from.iter().position(|f| *f == Some(c)));
        if shown.is_some() && self.on_air.page_now().is_some() {
            // The same slide drawn again: no transition to itself.
            self.on_air.same_as(self.live_page());
        }
        let all = self.slides.len();
        let what = match files.as_slice() {
            [one] => file_name(one),
            _ => format!("{} presentations", files.len()),
        };
        self.note(format!("{what} loaded – {all} slides"));
        if let (Some(part), Some(before)) = (replaced, before) {
            self.tell_replaced(part, &before, &from);
        }
    }

    /// The slides have other places now: `to` says where one went.
    pub(super) fn follow_slides(&mut self, to: impl Fn(usize) -> Option<usize>) {
        let last = self.slides.len().saturating_sub(1);
        if let Some(c) = self.player.current {
            // The slide on the outputs stays the same one when others came or went before it.
            let now = to(c).unwrap_or(c).min(last);
            self.player.current = (!self.slides.is_empty()).then_some(now);
            self.player.step = self.player.step.min(self.steps_of(now));
        }
        self.player.previous = None;
        self.selected = self.selected.and_then(to).filter(|s| *s <= last);
    }

    /// Whether a presentation changed on the disk (every two seconds).
    pub(super) fn look_at_file(&mut self) {
        if let Some(r) = self.mtime_rx.as_ref().map(|rx| rx.try_recv()) {
            match r {
                Ok(now) => {
                    self.mtime_rx = None;
                    let changed = |(f, m): &(PathBuf, Option<SystemTime>)| {
                        let l = self.loaded.iter().find(|l| l.file == *f);
                        m.is_some() && l.is_none_or(|l| l.mtime != *m)
                    };
                    if self.deck.is_some() && !self.sorting() && now.iter().any(changed) {
                        self.changed_on_disk = true;
                    }
                }
                Err(TryRecvError::Disconnected) => self.mtime_rx = None,
                Err(TryRecvError::Empty) => {}
            }
        } else if self.deck.is_some()
            && self.loading.is_none()
            && self.last_mtime_check.elapsed() > Duration::from_secs(2)
        {
            self.last_mtime_check = Instant::now();
            let (tx, rx) = channel();
            // One that could not be opened: only when it is another file than then.
            let files = self.show.files();
            let files: Vec<PathBuf> = files
                .into_iter()
                .filter(|f| self.loaded.iter().any(|l| l.file == *f))
                .collect();
            std::thread::spawn(move || {
                let now = files.into_iter().map(|f| {
                    let m = mtime(&f);
                    (f, m)
                });
                let _ = tx.send(now.collect::<Vec<_>>());
            });
            self.mtime_rx = Some(rx);
        }
    }

    /// The first slide of a presentation.
    pub(super) fn start_of(&self, part: usize) -> Option<usize> {
        let mut own = (0..self.slides.len()).filter(|i| self.slides[*i].part == part);
        let first = own.clone().next();
        own.find(|i| !self.skipped(*i)).or(first)
    }

    pub(super) fn skipped(&self, slide: usize) -> bool {
        self.show.slides.get(slide).is_some_and(|s| s.skip)
    }

    /// The presentation of a slide (0: the first).
    pub(super) fn part_of(&self, slide: usize) -> usize {
        self.slides.get(slide).map_or(0, |s| s.part)
    }

    pub(super) fn aspect_of(&self, slide: usize) -> f32 {
        let part = self.part_of(slide);
        self.deck.as_ref().map_or(16.0 / 9.0, |d| d.aspect(part))
    }

    fn pick_more(&mut self, ctx: &egui::Context) {
        if let Some(files) = rfd::FileDialog::new()
            .add_filter(
                "Presentations and pictures",
                crate::showfolder::PRESENTATIONS,
            )
            .pick_files()
        {
            self.add_presentations(&files, ctx);
        }
    }

    /// Put presentations at the end of the show. In a show folder they are copied into it.
    pub(super) fn add_presentations(&mut self, files: &[PathBuf], ctx: &egui::Context) {
        let folder = self
            .show_file
            .as_deref()
            .and_then(crate::showfolder::folder_of);
        let mut added = false;
        for f in files {
            if !crate::showfolder::is_presentation(f) {
                self.note(format!("Not a presentation: {}", file_name(f)));
                continue;
            }
            let file = match &folder {
                Some(d) => match crate::showfolder::bring_in(f, d) {
                    Ok(p) => p,
                    Err(e) => {
                        self.note(e);
                        continue;
                    }
                },
                None => f.clone(),
            };
            self.show.more.push(Part {
                file,
                play: PartCfg::default(),
            });
            added = true;
        }
        if added {
            self.load(ctx);
        }
    }

    fn pick_replacement(&mut self, part: usize, ctx: &egui::Context) {
        let mut dialog = rfd::FileDialog::new().add_filter(
            "Presentations and pictures",
            crate::showfolder::PRESENTATIONS,
        );
        if let Some(d) = self.show.files().get(part).and_then(|f| f.parent()) {
            dialog = dialog.set_directory(d);
        }
        if let Some(f) = dialog.pick_file() {
            self.replace_presentation(part, &f, ctx);
        }
    }

    /// Another file, such as a newer version, in place of a presentation. The slides keep their
    /// settings as after a change of the file itself. In a show folder the file is copied into it;
    /// the one from before stays where it is.
    pub(super) fn replace_presentation(&mut self, part: usize, file: &Path, ctx: &egui::Context) {
        if self.live() {
            self.locked();
            return;
        }
        if self.sorting() || self.loading.is_some() {
            self.note("The presentation is still being read or saved – one moment");
            return;
        }
        if !crate::showfolder::is_presentation(file) {
            self.note(format!("Not a presentation: {}", file_name(file)));
            return;
        }
        let Some(old) = self.show.files().get(part).cloned() else {
            return;
        };
        if old == file {
            // The same file: read it again if it has changed.
            self.load(ctx);
            return;
        }
        let folder = self
            .show_file
            .as_deref()
            .and_then(crate::showfolder::folder_of);
        let new = match folder.map(|d| crate::showfolder::bring_in(file, &d)) {
            None => file.to_path_buf(),
            Some(Ok(p)) => p,
            Some(Err(e)) => {
                self.note(e);
                return;
            }
        };
        self.replacing = Some(Replacing {
            part,
            copied: new != file,
            file: new,
        });
        self.load(ctx);
    }

    /// The presentations in another order, or some left out.
    pub(super) fn rearrange(&mut self, order: &[usize], ctx: &egui::Context) {
        if self.sorting() {
            self.note("The new order is still being saved – one moment");
            return;
        }
        if self.replacing.is_some() {
            self.note("A presentation is being replaced – one moment");
            return;
        }
        let on_air = self.player.current.map(|c| self.part_of(c));
        if on_air.is_some_and(|p| !order.contains(&p)) {
            self.note("This presentation is on the outputs – show another one or reset first");
            return;
        }
        let before = self.show.slides.clone();
        self.show.rearrange(order);
        // Where each slide is now, for the slide on air.
        let mut place = vec![None; before.len()];
        let mut at = 0;
        for from in order {
            for (i, s) in before.iter().enumerate() {
                if s.part == *from {
                    place[i] = Some(at);
                    at += 1;
                }
            }
        }
        self.player.current = self
            .player
            .current
            .and_then(|c| place.get(c).copied().flatten());
        self.slides_moved();
        self.selected = None;
        // The slide list follows at once, from what is in the memory.
        let files = self.show.files();
        let have = |f: &PathBuf| self.loaded.iter().find(|l| l.file == *f).cloned();
        let all: Vec<Option<Loaded>> = files.iter().map(have).collect();
        if all.iter().all(Option::is_some) {
            self.loading = None;
            self.finish_load(all.into_iter().flatten().map(Ok).collect());
        } else {
            self.load(ctx);
        }
    }

    /// The heading of a presentation in the slide list. Only in a show with several.
    pub(super) fn part_heading(&mut self, ui: &mut egui::Ui, part: usize) {
        let files = self.show.files();
        let Some(file) = files.get(part) else { return };
        let live = self.live();
        let ctx = ui.ctx().clone();
        let mut order: Option<Vec<usize>> = None;
        let mut play = false;
        let mut replace = false;
        ui.push_id(("part", part), |ui| {
            Frame::new()
                .fill(ui_kit::c::BG3)
                .corner_radius(CornerRadius::same(2))
                .inner_margin(Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if !live {
                                let menu = egui::Popup::menu(
                                    &ui.add(
                                        icon_only(Icon::Settings, "This presentation")
                                            .quiet()
                                            .small(),
                                    ),
                                );
                                menu.show(|ui| {
                                    let all: Vec<usize> = (0..files.len()).collect();
                                    if let Some(p) = self.show.part_mut(part) {
                                        ui.checkbox(&mut p.looped, "Go round").on_hover_text(
                                            "After the last slide, timed slides begin again with \
                                             the first one of this presentation",
                                        );
                                    }
                                    let mut swap = |a: usize, b: usize| {
                                        let mut o = all.clone();
                                        o.swap(a, b);
                                        order = Some(o);
                                    };
                                    if part > 0
                                        && ui.add(button(Icon::Up, "Earlier").quiet()).clicked()
                                    {
                                        swap(part, part - 1);
                                    }
                                    if part + 1 < files.len()
                                        && ui.add(button(Icon::Down, "Later").quiet()).clicked()
                                    {
                                        swap(part, part + 1);
                                    }
                                    if ui
                                        .add(button(Icon::Refresh, "Replace").quiet())
                                        .on_hover_text(REPLACE)
                                        .clicked()
                                    {
                                        replace = true;
                                    }
                                    if ui
                                        .add(button(Icon::Close, "Take out of the show").quiet())
                                        .on_hover_text("The file stays where it is")
                                        .clicked()
                                    {
                                        order = Some(
                                            all.iter().copied().filter(|p| *p != part).collect(),
                                        );
                                    }
                                });
                            }
                            if ui
                                .add(
                                    icon_only(Icon::Play, "Show its first slide")
                                        .quiet()
                                        .small(),
                                )
                                .clicked()
                            {
                                play = true;
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                let looped = self.show.part(part).is_some_and(|p| p.looped);
                                let name = file
                                    .file_stem()
                                    .map(|n| n.to_string_lossy().to_string())
                                    .unwrap_or_default();
                                let text = format!(
                                    "{}. {name}{}",
                                    part + 1,
                                    if looped { " (goes round)" } else { "" }
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(text).color(ui_kit::c::TEXT_STRONG),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(file.display().to_string());
                            });
                        });
                    });
                });
        });
        if play {
            self.goto_by(self.start_of(part), logui::Why::Clicked);
        }
        if replace {
            self.pick_replacement(part, &ctx);
        }
        if let Some(o) = order.filter(|o| !o.is_empty()) {
            self.rearrange(&o, &ctx);
        }
    }

    /// Below the slides: another presentation, or a newer version of the only one (with several,
    /// each has it in its heading).
    pub(super) fn add_button(&mut self, ui: &mut egui::Ui) {
        if self.live() {
            return;
        }
        ui.add_space(6.0);
        if ui
            .add(button(Icon::Plus, "Add presentation").quiet())
            .on_hover_text("It follows the last slide, without a gap")
            .clicked()
        {
            let ctx = ui.ctx().clone();
            self.pick_more(&ctx);
        }
        if self.show.more.is_empty()
            && ui
                .add(button(Icon::Refresh, "Replace presentation").quiet())
                .on_hover_text(REPLACE)
                .clicked()
        {
            let ctx = ui.ctx().clone();
            self.pick_replacement(0, &ctx);
        }
    }
}
