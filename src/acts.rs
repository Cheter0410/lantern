//! What a shape does while it stays on the slide: PowerPoint's motion paths and emphasis – it
//! moves, grows, turns, blinks, changes its colour – and how it looks from then on. The pages for
//! the steps after it are drawn with the shape in its new place (`styled`).

use crate::builds::{
    apply, named, prefix_of, qname, rewrite, shape, start_tag_end, Builds, Target, FILLS,
};
use std::ops::Range;

type Edits = Vec<(Range<usize>, String)>;
type Node<'a, 'i> = roxmltree::Node<'a, 'i>;

/// Where a shape is, against the place the page has it in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Moved by this, in parts of the slide.
    pub at: [f32; 2],
    pub size: [f32; 2],
    /// Degrees, clockwise.
    pub turn: f32,
    /// How much of it shows: 1 all, 0 nothing.
    pub alpha: f32,
}

impl Default for Pose {
    fn default() -> Self {
        Pose {
            at: [0.0; 2],
            size: [1.0; 2],
            turn: 0.0,
            alpha: 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Along these points, in parts of the slide.
    Path(Vec<[f32; 2]>),
    Size([f32; 2]),
    Turn(f32),
    /// Gone for the first half of the time.
    Blink,
    /// See-through from now on: this much of it shows.
    Alpha(f32),
    /// Not there.
    Hide,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Act {
    pub change: Change,
    /// Seconds after the click, and for one way.
    pub start: f32,
    pub len: f32,
    /// Parts of the time in which it gets faster and slower.
    pub ease: [f32; 2],
    /// Back the same way.
    pub back: bool,
    /// How often; without end: infinite.
    pub times: f32,
    /// Seconds from one time to the next, when the whole effect is repeated and this is only a
    /// part of it (0: one follows the other), and how far into the effect this part begins.
    pub every: f32,
    pub wait: f32,
    /// It stays as it is at the end.
    pub stays: bool,
    /// Without end, but only until the next click.
    pub till_next: bool,
    /// The step it began with, when that was an earlier one (from 1; 0: this one). `start`
    /// then counts from there.
    pub from: usize,
}

impl Default for Act {
    fn default() -> Self {
        Act {
            change: Change::Hide,
            start: 0.0,
            len: 0.001,
            ease: [0.0; 2],
            back: false,
            times: 1.0,
            every: 0.0,
            wait: 0.0,
            stays: false,
            till_next: false,
            from: 0,
        }
    }
}

impl Act {
    /// When it is over (for one without end: when it has begun).
    pub fn end(&self) -> f32 {
        if self.endless() {
            return self.start + 0.05;
        }
        self.start - self.wait + self.round() * self.times
    }

    pub fn endless(&self) -> bool {
        self.times.is_infinite()
    }

    fn once(&self) -> f32 {
        self.len.max(0.001) * if self.back { 2.0 } else { 1.0 }
    }

    /// Seconds from one time to the next.
    fn round(&self) -> f32 {
        self.every.max(self.wait + self.once())
    }

    /// Change `p` as it is at `now`; false: not to see now.
    pub fn apply(&self, p: &mut Pose, now: f32) -> bool {
        let t = now - self.start;
        if t < 0.0 {
            return true;
        }
        let mut over = false;
        let k = if t + self.wait >= self.round() * self.times {
            if !self.stays {
                return true;
            }
            over = true;
            1.0
        } else {
            // Within this time round; before its part of the effect: nothing yet.
            let t = (t + self.wait) % self.round() - self.wait;
            if t < 0.0 {
                return true;
            }
            let k = (t / self.len.max(0.001)).min(self.once() / self.len.max(0.001));
            ease(if k > 1.0 { 2.0 - k } else { k }, self.ease)
        };
        match &self.change {
            Change::Path(points) => p.at = along(points, k),
            Change::Size(s) => {
                for (v, s) in p.size.iter_mut().zip(s) {
                    *v *= 1.0 + (s - 1.0) * k;
                }
            }
            Change::Turn(d) => p.turn += d * k,
            Change::Blink => return over || k >= 0.5,
            Change::Alpha(a) => p.alpha = *a,
            Change::Hide => return false,
        }
        true
    }
}

fn ease(t: f32, [a, d]: [f32; 2]) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let r = 1.0 / (1.0 - a / 2.0 - d / 2.0);
    if t < a {
        r * t * t / (2.0 * a)
    } else if t <= 1.0 - d {
        r * (t - a / 2.0)
    } else {
        let over = t - (1.0 - d);
        r * (t - a / 2.0 - over * over / (2.0 * d))
    }
}

fn along(points: &[[f32; 2]], k: f32) -> [f32; 2] {
    let far = |a: &[f32; 2], b: &[f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
    let all: f32 = points.windows(2).map(|w| far(&w[0], &w[1])).sum();
    let mut left = all * k;
    for w in points.windows(2) {
        let l = far(&w[0], &w[1]);
        if l >= left && l > 0.0 {
            let t = left / l;
            return std::array::from_fn(|i| w[0][i] + (w[1][i] - w[0][i]) * t);
        }
        left -= l;
    }
    points.last().copied().unwrap_or_default()
}

/// The points of `M 0 0 L 0.25 0 C … Z E`.
fn path(s: &str) -> Vec<[f32; 2]> {
    // A letter may stand right before its number; "E" alone is the end, "1E-6" a number.
    let mut words: Vec<String> = Vec::new();
    for w in s.split([' ', ',', '\n', '\t']).filter(|w| !w.is_empty()) {
        let mut rest = w;
        while let Some(c) = rest.chars().next().filter(char::is_ascii_alphabetic) {
            words.push(c.to_string());
            rest = &rest[1..];
        }
        if !rest.is_empty() {
            words.push(rest.to_string());
        }
    }
    let mut out: Vec<[f32; 2]> = Vec::new();
    let mut cmd = 'M';
    let mut nums: Vec<f32> = Vec::new();
    let mut first = [0.0; 2];
    for w in &words {
        if let Some(c) = w.chars().next().filter(char::is_ascii_alphabetic) {
            if c.eq_ignore_ascii_case(&'z') {
                out.push(first);
            }
            cmd = c;
            nums.clear();
            continue;
        }
        let Some(v) = w.parse::<f32>().ok().filter(|v| v.is_finite()) else {
            continue;
        };
        nums.push(v.clamp(-20.0, 20.0));
        let need = if cmd.eq_ignore_ascii_case(&'c') { 6 } else { 2 };
        if nums.len() < need {
            continue;
        }
        let here = out.last().copied().unwrap_or_default();
        let from = if cmd.is_ascii_lowercase() {
            here
        } else {
            [0.0; 2]
        };
        let p = |i: usize| [nums[i] + from[0], nums[i + 1] + from[1]];
        if need == 6 {
            let (a, b, c) = (p(0), p(2), p(4));
            for n in 1..=16 {
                let t = n as f32 / 16.0;
                let u = 1.0 - t;
                out.push(std::array::from_fn(|i| {
                    u * u * u * here[i]
                        + 3.0 * u * u * t * a[i]
                        + 3.0 * u * t * t * b[i]
                        + t * t * t * c[i]
                }));
            }
        } else {
            out.push(p(0));
            if cmd.eq_ignore_ascii_case(&'m') {
                first = p(0);
            }
        }
        nums.clear();
    }
    out
}

/// What gets a new colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Fill,
    Text,
    Line,
    // Of the letters; the colour is "1" or "0".
    Bold,
    Italic,
    Underline,
}

impl Place {
    /// Of the letters, without a colour.
    pub fn mark(self) -> bool {
        matches!(self, Place::Bold | Place::Italic | Place::Underline)
    }
}

/// A new colour, or other letters.
#[derive(Clone, Debug, PartialEq)]
pub struct Paint {
    pub place: Place,
    /// The colour as the file has it (`<a:srgbClr …/>`).
    pub color: String,
    pub start: f32,
    pub len: f32,
    /// For good (else only for its time).
    pub stays: bool,
    /// Letter by letter, from the left.
    pub letters: bool,
}

/// How long an effect takes that goes from letter to letter (or word to word).
fn by_letters(e: Node) -> Option<f32> {
    let it = named(e, "iterate")?;
    let words = match it.attribute("type")? {
        "lt" => false,
        "wd" => true,
        _ => return None,
    };
    let num = |n: Node| n.attribute("val")?.parse::<f32>().ok();
    let gap = match (named(it, "tmAbs"), named(it, "tmPct")) {
        (Some(n), _) => num(n)?,
        // Of the time of one letter.
        (_, Some(n)) => num(n)? / 100_000.0 * 500.0,
        _ => return None,
    };
    let tgt = e.descendants().find(|n| n.tag_name().name() == "spTgt")?;
    let range = tgt.descendants().find(|n| n.tag_name().name() == "pRg");
    let range = range.and_then(|r| {
        let v = |a: &str| r.attribute(a)?.parse::<usize>().ok();
        Some(v("st")?..=v("end")?)
    });
    let body = named(shape(e.document(), tgt.attribute("spid")?)?, "txBody")?;
    let text: String = body
        .children()
        .filter(|n| n.tag_name().name() == "p")
        .enumerate()
        .filter(|(i, _)| range.as_ref().is_none_or(|r| r.contains(i)))
        .flat_map(|(_, p)| p.descendants())
        .filter(|n| n.tag_name().name() == "t")
        .filter_map(|n| n.text())
        .collect::<Vec<_>>()
        .join(" ");
    let n = if words {
        text.split_whitespace().count()
    } else {
        text.chars().count()
    };
    Some((n as f32 * gap / 1000.0).clamp(0.05, crate::builds::MAX_WAIT))
}

/// Letters bold, slanted or underlined (`set`, or `anim` from value to value), and shapes
/// see-through. `start`: seconds after the click.
fn read_set(b: Node, e: Node, start: f32, acts: &mut Vec<Act>, paints: &mut Vec<Paint>) {
    let Some(ctn) = named(b, "cBhvr").and_then(|c| named(c, "cTn")) else {
        return;
    };
    let name = b.descendants().find(|n| n.tag_name().name() == "attrName");
    let place = match name.and_then(|n| n.text()) {
        Some("style.fontWeight") => Some(Place::Bold),
        Some("style.fontStyle") => Some(Place::Italic),
        Some("style.textDecorationUnderline") => Some(Place::Underline),
        Some("style.opacity") => None,
        _ => return,
    };
    let value = |n: Node| {
        let v = n
            .descendants()
            .find(|v| matches!(v.tag_name().name(), "strVal" | "fltVal" | "boolVal"))?;
        v.attribute("val").map(str::to_string)
    };
    let dur = ctn.attribute("dur").and_then(|d| d.parse::<f32>().ok());
    let len = (dur.unwrap_or(1.0) / 1000.0).clamp(0.001, crate::builds::MAX_WAIT);
    let holds = dur.is_none() || matches!(ctn.attribute("fill"), Some("hold" | "freeze"));
    let is_set = b.tag_name().name() == "set";
    let Some(place) = place else {
        let to = named(b, "to").and_then(value).and_then(|v| v.parse().ok());
        if let (true, Some(v)) = (is_set, to.filter(|v: &f32| v.is_finite())) {
            acts.push(Act {
                change: Change::Alpha(v.clamp(0.0, 1.0)),
                // The first picture is still the one before.
                start: start.max(0.02),
                len,
                stays: holds,
                ..Act::default()
            });
        }
        return;
    };
    let on = |v: &str| matches!(v, "bold" | "italic" | "true" | "1");
    let mut one = Paint {
        place,
        color: String::new(),
        start,
        len: 0.001,
        stays: true,
        letters: false,
    };
    let yes = |v: bool| if v { "1" } else { "0" }.to_string();
    if is_set {
        let Some(v) = named(b, "to").and_then(value) else {
            return;
        };
        one.color = yes(on(&v));
        one.stays = holds;
        if !holds {
            one.len = len;
        } else if let Some(secs) = by_letters(e) {
            one.letters = true;
            one.len = secs;
        }
    } else {
        // At these parts of the time these values.
        let tavs: Vec<(f32, bool)> = b
            .descendants()
            .filter(|n| n.tag_name().name() == "tav")
            .filter_map(|n| {
                let at = n.attribute("tm")?.parse::<f32>().ok()? / 100_000.0;
                Some((at.clamp(0.0, 1.0), on(&value(n)?)))
            })
            .collect();
        let Some(first) = tavs.iter().position(|(_, v)| *v) else {
            return;
        };
        let from = tavs[first].0;
        let until = tavs.iter().skip(first).find(|(_, v)| !v).map(|(t, _)| *t);
        one.color = yes(true);
        one.start += from * len;
        one.stays = until.is_none() && holds;
        if !one.stays {
            one.len = ((until.unwrap_or(1.0) - from) * len).max(0.001);
        }
    }
    paints.push(one);
}

/// What an emphasis or a motion path does. `start`: when it begins, in seconds after the click.
pub fn read(e: Node, start: f32, whole: bool) -> (Vec<Act>, Vec<Paint>) {
    let (mut acts, mut paints) = (Vec::new(), Vec::new());
    let blink = e.attribute("presetClass") == Some("emph") && e.attribute("presetID") == Some("35");
    // Repeated as a whole: how long all of it takes.
    let forever = |n: Node| {
        n.attribute("repeatCount") == Some("indefinite")
            || n.attribute("repeatDur") == Some("indefinite")
    };
    let repeats = |n: Node| {
        forever(n)
            || (n.attribute("repeatCount"))
                .and_then(|r| r.parse::<f32>().ok())
                .is_some_and(|r| r != 1000.0)
    };
    let till_next = |n: Node| {
        named(n, "endCondLst").is_some_and(|l| {
            l.children()
                .any(|c| matches!(c.attribute("evt"), Some("onNext" | "onClick")))
        })
    };
    let ms_of = |n: Node| n.attribute("dur").and_then(|d| d.parse::<f32>().ok());
    let part = |v: Option<&str>| v.and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0) / 100_000.0;
    for b in e.descendants() {
        let kind = b.tag_name().name();
        let wait_of = |ctn: Node| -> f32 {
            ctn.ancestors()
                .take_while(|n| *n != e)
                .filter(|n| n.tag_name().name() == "cTn")
                .map(crate::builds::delay)
                .sum()
        };
        if kind == "set" || (kind == "anim" && !blink) {
            let wait = named(b, "cBhvr").and_then(|c| named(c, "cTn"));
            let start = start + wait.map_or(0.0, wait_of) / 1000.0;
            let start = start.clamp(0.0, crate::builds::MAX_WAIT);
            read_set(b, e, start, &mut acts, &mut paints);
            continue;
        }
        if !matches!(kind, "animMotion" | "animScale" | "animRot" | "animClr")
            && !(blink && kind == "anim")
        {
            continue;
        }
        let Some(ctn) = named(b, "cBhvr").and_then(|c| named(c, "cTn")) else {
            continue;
        };
        // On the behaviour itself, or on the effect around it.
        let attr = |n: &str| ctn.attribute(n).or_else(|| e.attribute(n));
        let Some(ms) = ctn.attribute("dur").and_then(|d| d.parse::<f32>().ok()) else {
            continue;
        };
        let on = |n: &str| matches!(attr(n), Some("1" | "true"));
        let back = on("autoRev");
        let wait = wait_of(ctn);
        let start = (start + wait / 1000.0).clamp(0.0, crate::builds::MAX_WAIT);
        let len = (ms / 1000.0).clamp(0.001, crate::builds::MAX_WAIT);
        let endless = forever(ctn) || forever(e);
        let times = if endless {
            f32::INFINITY
        } else {
            attr("repeatCount")
                .and_then(|r| r.parse::<f32>().ok())
                .map_or(1.0, |r| (r / 1000.0).clamp(0.1, 100.0))
        };
        // The effect as a whole again and again: its parts keep their order.
        let whole_again = !repeats(ctn) && repeats(e);
        let every = if whole_again {
            e.descendants()
                .filter(|n| *n != e && n.tag_name().name() == "cTn")
                .filter_map(|n| Some((n, ms_of(n)?)))
                .map(|(n, ms)| {
                    let two = matches!(n.attribute("autoRev"), Some("1" | "true")) || back;
                    wait_of(n) + ms * if two { 2.0 } else { 1.0 }
                })
                .fold(0.0, f32::max)
                / 1000.0
        } else {
            0.0
        };
        let (a, d) = (part(attr("accel")).clamp(0.0, 1.0), part(attr("decel")));
        let mut stays = !endless && !back && attr("fill") != Some("remove");
        let pair = |n: Node| -> Option<[f32; 2]> {
            let v = |a: &str| n.attribute(a)?.parse::<f32>().ok();
            Some([v("x")? / 100_000.0, v("y")? / 100_000.0])
        };
        let change = match kind {
            "animMotion" => {
                let p = b.attribute("path").map(path).unwrap_or_default();
                (p.len() > 1).then_some(Change::Path(p))
            }
            "animScale" => named(b, "by")
                .or_else(|| named(b, "to"))
                .and_then(pair)
                .map(|s| Change::Size(s.map(|v| v.clamp(0.0, 20.0)))),
            "animRot" => b
                .attribute("by")
                .and_then(|v| v.parse::<f32>().ok())
                .map(|v| Change::Turn(v / 60_000.0)),
            "animClr" => {
                let place = b
                    .descendants()
                    .find(|n| n.tag_name().name() == "attrName")
                    .and_then(|n| match n.text()? {
                        "fillcolor" | "fill.color" => Some(Place::Fill),
                        "style.color" => Some(Place::Text),
                        "stroke.color" => Some(Place::Line),
                        _ => None,
                    });
                let color = named(b, "to").and_then(|t| t.first_element_child());
                if let (Some(place), Some(c), true) = (place, color, stays) {
                    paints.push(Paint {
                        place,
                        color: b.document().input_text()[c.range()].to_string(),
                        start,
                        len,
                        stays: true,
                        letters: false,
                    });
                }
                None
            }
            _ => {
                stays = false;
                Some(Change::Blink)
            }
        };
        let Some(change) = change else { continue };
        let round = matches!(change, Change::Turn(d) if (d * times / 360.0).fract().abs() < 1e-3);
        if stays && !whole && !round {
            // One paragraph can't stay beside its place on the page.
            continue;
        }
        acts.push(Act {
            change,
            start,
            len,
            ease: [a, d.clamp(0.0, 1.0 - a)],
            back,
            times,
            every,
            wait: if whole_again { wait / 1000.0 } else { 0.0 },
            stays,
            till_next: endless && (till_next(ctn) || till_next(e)),
            from: 0,
        });
    }
    (acts, paints)
}

// ---------------------------------------------------------------- how it looks afterwards

/// A shape as its emphasis and its ways left it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Look {
    pub pose: Pose,
    fill: Option<String>,
    text: Option<String>,
    line: Option<String>,
    /// Bold, slanted, underlined.
    marks: [Option<bool>; 3],
}

pub type Looks = Vec<(Target, Look)>;

impl Builds {
    /// How the shapes look after `step` clicks, when it is not as in the file.
    pub fn looks_at(&self, step: usize) -> Looks {
        self.looks(step, step)
    }

    /// The places after `poses` clicks with the colours after `colors` (with one more click of
    /// colours also those that go again).
    pub fn looks(&self, poses: usize, colors: usize) -> Looks {
        let mut out = Looks::new();
        fn of<'a>(out: &'a mut Looks, t: &Target) -> &'a mut Look {
            let i = out.iter().position(|(o, _)| o == t).unwrap_or_else(|| {
                out.push((t.clone(), Look::default()));
                out.len() - 1
            });
            &mut out[i].1
        }
        for (k, c) in self.clicks.iter().enumerate() {
            if k < poses {
                let mut acts: Vec<_> = c.acts.iter().collect();
                acts.sort_by(|a, b| a.1.end().total_cmp(&b.1.end()));
                for (t, a) in acts {
                    if a.endless() {
                        // At rest it is where it was.
                        continue;
                    }
                    a.apply(&mut of(&mut out, t).pose, f32::MAX);
                }
            }
            if k < colors {
                for (t, p) in &c.paints {
                    if !p.stays && !(poses < colors && k + 1 == colors) {
                        continue;
                    }
                    let look = of(&mut out, t);
                    if p.place.mark() {
                        let i = match p.place {
                            Place::Bold => 0,
                            Place::Italic => 1,
                            _ => 2,
                        };
                        look.marks[i] = Some(p.color == "1");
                        continue;
                    }
                    let place = match p.place {
                        Place::Fill => &mut look.fill,
                        Place::Text => &mut look.text,
                        _ => &mut look.line,
                    };
                    *place = Some(p.color.clone());
                }
            }
        }
        out.retain(|(_, l)| *l != Look::default());
        out
    }

    /// What is to be seen after `step` clicks, but only partly see-through, and how much of it
    /// shows.
    pub fn veils_at(&self, step: usize) -> Vec<(Target, f32)> {
        let hidden = self.hidden_at(step);
        let all: Vec<(Target, f32)> = self
            .looks_at(step)
            .into_iter()
            .filter(|(t, l)| l.pose.alpha < 0.999 && !hidden.contains(t))
            .map(|(t, l)| (t, l.pose.alpha))
            .collect();
        // Text in a shape that is see-through itself goes with it.
        let whole = |spid: &str| all.iter().any(|(o, _)| o.paras.is_none() && o.spid == spid);
        let own = |t: &Target| t.paras.is_none() || !whole(&t.spid);
        all.iter().filter(|(t, _)| own(t)).cloned().collect()
    }

    /// What still moves without end when click `k` (from 0) comes, and goes on after it.
    pub fn running_at(&self, k: usize) -> Vec<(Target, Act)> {
        let mut out = Vec::new();
        for (j, c) in self.clicks.iter().enumerate().take(k) {
            for (t, a) in &c.acts {
                if a.endless() && !a.till_next {
                    let mut a = a.clone();
                    a.from = j + 1;
                    out.push((t.clone(), a));
                }
            }
        }
        out
    }
}

const MAIN: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";

fn solid(color: &str) -> String {
    format!("<LA:solidFill xmlns:LA=\"{MAIN}\">{color}</LA:solidFill>")
}

/// A start tag with one attribute set.
fn with_attr(tag: &str, name: &str, value: &str) -> String {
    let tag = crate::layers::without_attr(tag, name);
    let end = if tag.ends_with("/>") { "/>" } else { ">" };
    format!("{} {name}=\"{value}\"{end}", tag.trim_end_matches(end))
}

/// The slide with its shapes in their new places and colours; `size` of the slide in EMU.
pub fn styled(xml: &str, looks: &[(Target, Look)], size: (u64, u64)) -> Result<String, String> {
    let mut xml = xml.to_string();
    let edit = |xml: &mut String, f: &dyn Fn(&str, &roxmltree::Document, &mut Edits)| {
        let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
        let mut edits = Edits::new();
        f(xml, &doc, &mut edits);
        *xml = apply(xml, edits);
        Ok::<(), String>(())
    };
    // One after the other: one edit may lie within another.
    for (t, look) in looks {
        if t.paras.is_none() && look.pose != Pose::default() {
            edit(&mut xml, &|x, d, e| place(x, d, t, &look.pose, size, e))?;
        }
        if let Some(c) = look.fill.as_ref().filter(|_| t.paras.is_none()) {
            edit(&mut xml, &|x, d, e| {
                if let Some(pr) = shape(d, &t.spid).and_then(|s| named(s, "spPr")) {
                    let after = &["xfrm", "prstGeom", "custGeom"];
                    e.push(rewrite(x, pr, FILLS, &solid(c), after, &[], false));
                }
            })?;
        }
        if let Some(c) = look.line.as_ref().filter(|_| t.paras.is_none()) {
            edit(&mut xml, &|x, d, e| {
                let Some(pr) = shape(d, &t.spid).and_then(|s| named(s, "spPr")) else {
                    return;
                };
                e.push(match named(pr, "ln") {
                    Some(ln) => rewrite(x, ln, FILLS, &solid(c), &[], &[], false),
                    None => {
                        let mut after = FILLS.to_vec();
                        after.extend(["xfrm", "prstGeom", "custGeom"]);
                        let ln = format!("<LA:ln xmlns:LA=\"{MAIN}\">{}</LA:ln>", solid(c));
                        rewrite(x, pr, &[], &ln, &after, &[], false)
                    }
                });
            })?;
        }
        for (on, (name, yes, no)) in
            look.marks
                .iter()
                .zip([("b", "1", "0"), ("i", "1", "0"), ("u", "sng", "none")])
        {
            let Some(on) = on else { continue };
            let v = if *on { yes } else { no };
            edit(&mut xml, &|x, d, e| {
                for_runs(d, t, &mut |run| {
                    e.push(match named(run, "rPr") {
                        Some(pr) => {
                            let at = pr.range().start..start_tag_end(x, pr);
                            (at.clone(), with_attr(&x[at], name, v))
                        }
                        None => {
                            let at = start_tag_end(x, run);
                            let pr = qname(&prefix_of(x, run), "rPr");
                            (at..at, format!("<{pr} {name}=\"{v}\"/>"))
                        }
                    });
                });
            })?;
        }
        if let Some(c) = &look.text {
            edit(&mut xml, &|x, d, e| {
                for_runs(d, t, &mut |run| e.push(run_with(x, run, &solid(c))));
            })?;
        }
    }
    Ok(xml)
}

/// The pieces of text of a target.
fn for_runs(doc: &roxmltree::Document, t: &Target, f: &mut dyn FnMut(Node)) {
    let Some(body) = shape(doc, &t.spid).and_then(|s| named(s, "txBody")) else {
        return;
    };
    let paras = body.children().filter(|n| n.tag_name().name() == "p");
    for (i, p) in paras.enumerate() {
        let i = i as u32;
        if t.paras.is_some_and(|(a, b)| i < a || i > b) {
            continue;
        }
        for run in p.children() {
            if matches!(run.tag_name().name(), "r" | "fld") {
                f(run);
            }
        }
    }
}

/// A run with another fill.
fn run_with(xml: &str, run: Node, fill: &str) -> (Range<usize>, String) {
    match named(run, "rPr") {
        Some(pr) => rewrite(xml, pr, FILLS, fill, &["ln"], &[], false),
        None => {
            let at = start_tag_end(xml, run);
            let pr = qname(&prefix_of(xml, run), "rPr");
            (at..at, format!("<{pr}>{fill}</{pr}>"))
        }
    }
}

fn place(
    xml: &str,
    doc: &roxmltree::Document,
    t: &Target,
    p: &Pose,
    size: (u64, u64),
    edits: &mut Edits,
) {
    let Some(s) = shape(doc, &t.spid) else { return };
    let Some(x) = crate::layers::xfrm(s) else {
        return;
    };
    let num = |n: Node, a: &str| n.attribute(a).and_then(|v| v.parse::<f64>().ok());
    let (Some(off), Some(ext)) = (named(x, "off"), named(x, "ext")) else {
        return;
    };
    let (Some(ox), Some(oy)) = (num(off, "x"), num(off, "y")) else {
        return;
    };
    let (Some(cx), Some(cy)) = (num(ext, "cx"), num(ext, "cy")) else {
        return;
    };
    let one = |o: f64, c: f64, i: usize, all: u64| {
        let new = c * f64::from(p.size[i]);
        let at = o + (c - new) / 2.0 + f64::from(p.at[i]) * all as f64;
        (at.round() as i64, new.round().max(0.0) as i64)
    };
    let ((ox, cx), (oy, cy)) = (one(ox, cx, 0, size.0), one(oy, cy, 1, size.1));
    let name = |n: Node, l: &str| qname(&prefix_of(xml, n), l);
    let n = name(off, "off");
    edits.push((off.range(), format!("<{n} x=\"{ox}\" y=\"{oy}\"/>")));
    let n = name(ext, "ext");
    edits.push((ext.range(), format!("<{n} cx=\"{cx}\" cy=\"{cy}\"/>")));
    if p.turn.abs() > 1e-3 {
        let was = num(x, "rot").unwrap_or(0.0) / 60_000.0;
        let rot = ((was + f64::from(p.turn)).rem_euclid(360.0) * 60_000.0).round() as i64;
        let r = x.range().start..start_tag_end(xml, x);
        edits.push((r.clone(), with_attr(&xml[r], "rot", &rot.to_string())));
    }
    // Letters and outlines grow along.
    let k = f64::from((p.size[0] * p.size[1]).sqrt());
    if (k - 1.0).abs() > 1e-3 {
        for n in s.descendants() {
            let (a, least) = match n.tag_name().name() {
                "rPr" | "endParaRPr" | "defRPr" => ("sz", 100.0),
                "ln" => ("w", 0.0),
                _ => continue,
            };
            if let Some(v) = num(n, a) {
                let v = (v * k).round().max(least) as i64;
                let r = n.range().start..start_tag_end(xml, n);
                edits.push((r.clone(), with_attr(&xml[r], a, &v.to_string())));
            }
        }
    }
}

// ---------------------------------------------------------------- what the layout says

/// The placeholder of a layout or master for one with this type and number.
fn holder<'a, 'i>(
    doc: &'a roxmltree::Document<'i>,
    kind: &str,
    idx: Option<&str>,
) -> Option<Node<'a, 'i>> {
    let same = |a: &str| {
        let plain = |k: &str| match k {
            "ctrTitle" | "title" => "title".to_string(),
            "subTitle" | "body" | "obj" => "body".to_string(),
            k => k.to_string(),
        };
        plain(a) == plain(kind)
    };
    let all: Vec<_> = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "ph")
        .collect();
    let hit = all
        .iter()
        .find(|n| idx.is_some() && n.attribute("idx") == idx)
        .or_else(|| {
            all.iter()
                .find(|n| same(n.attribute("type").unwrap_or("obj")))
        })?;
    hit.ancestors()
        .find(|n| matches!(n.tag_name().name(), "sp" | "pic"))
}

/// The slide with what its moving shapes take from the layout written out: their place, and the
/// size of their letters.
pub fn placed(xml: &str, b: &Builds, layout: Option<&str>, master: Option<&str>) -> String {
    let mut ids: Vec<&str> = Vec::new();
    for (t, a) in b.clicks.iter().flat_map(|c| &c.acts) {
        if (a.stays || a.endless()) && !ids.contains(&t.spid.as_str()) {
            ids.push(&t.spid);
        }
    }
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return xml.to_string();
    };
    if ids.is_empty() {
        return xml.to_string();
    }
    let ld = layout.and_then(|x| roxmltree::Document::parse(x).ok());
    let md = master.and_then(|x| roxmltree::Document::parse(x).ok());
    let mut edits = Edits::new();
    for id in ids {
        let Some(s) = shape(&doc, id) else { continue };
        let ph = s.descendants().find(|n| n.tag_name().name() == "ph");
        let mut kind = ph.map(|p| p.attribute("type").unwrap_or("obj").to_string());
        let idx = ph.and_then(|p| p.attribute("idx"));
        let mut from = Vec::new();
        if let Some(k) = &mut kind {
            if let Some(h) = ld.as_ref().and_then(|d| holder(d, k, idx)) {
                // The master knows only the types.
                let t = h.descendants().find(|n| n.tag_name().name() == "ph");
                if let Some(t) = t.and_then(|p| p.attribute("type")) {
                    *k = t.to_string();
                }
                from.push(h);
            }
            from.extend(md.as_ref().and_then(|d| holder(d, k, None)));
        }
        if let (Some(pr), None) = (named(s, "spPr"), crate::layers::xfrm(s)) {
            let x = from.iter().find_map(|h| crate::layers::xfrm(*h));
            let v = |c: &str, a: &str| {
                let n = named(x?, c)?.attribute(a)?;
                n.parse::<i64>().ok()
            };
            if let (Some(ox), Some(oy), Some(cx), Some(cy)) =
                (v("off", "x"), v("off", "y"), v("ext", "cx"), v("ext", "cy"))
            {
                let new = format!(
                    "<LA:xfrm xmlns:LA=\"{MAIN}\"><LA:off x=\"{ox}\" y=\"{oy}\"/><LA:ext cx=\"{cx}\" cy=\"{cy}\"/></LA:xfrm>"
                );
                edits.push(rewrite(xml, pr, &[], &new, &[], &[], false));
            }
        }
        let grows = b
            .clicks
            .iter()
            .flat_map(|c| &c.acts)
            .any(|(t, a)| t.spid == id && a.stays && matches!(a.change, Change::Size(_)));
        if !grows {
            continue;
        }
        let style = match kind.as_deref() {
            None => "otherStyle",
            Some("title" | "ctrTitle") => "titleStyle",
            Some("dt" | "ftr" | "sldNum") => "otherStyle",
            Some(_) => "bodyStyle",
        };
        let size = |list: Node, lvl: &str| {
            named(list, lvl)
                .and_then(|l| named(l, "defRPr"))
                .and_then(|r| r.attribute("sz"))
                .map(str::to_string)
        };
        for p in s.descendants().filter(|n| n.tag_name().name() == "p") {
            let lvl = named(p, "pPr")
                .and_then(|r| r.attribute("lvl")?.parse::<u8>().ok())
                .unwrap_or(0);
            let lvl = format!("lvl{}pPr", lvl + 1);
            let lists = std::iter::once(s).chain(from.iter().copied());
            let sz = lists
                .filter_map(|n| named(named(n, "txBody")?, "lstStyle"))
                .find_map(|l| size(l, &lvl))
                .or_else(|| {
                    let d = md.as_ref()?;
                    let l = d.descendants().find(|n| n.tag_name().name() == style)?;
                    size(l, &lvl)
                })
                .unwrap_or_else(|| "1800".into());
            for run in p
                .children()
                .filter(|n| matches!(n.tag_name().name(), "r" | "fld"))
            {
                match named(run, "rPr") {
                    Some(r) if r.attribute("sz").is_some() => {}
                    Some(r) => {
                        let at = r.range().start..start_tag_end(xml, r);
                        edits.push((at.clone(), with_attr(&xml[at], "sz", &sz)));
                    }
                    None => {
                        let at = start_tag_end(xml, run);
                        let pr = qname(&prefix_of(xml, run), "rPr");
                        edits.push((at..at, format!("<{pr} sz=\"{sz}\"/>")));
                    }
                }
            }
        }
    }
    apply(xml, edits)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn reads_paths() {
        assert_eq!(
            path("M -1.6E-6 2.2E-6 L 0.25 0.1 E").last(),
            Some(&[0.25, 0.1])
        );
        assert_eq!(path("M0,0 l0.1,0 l0.1,0.2").last(), Some(&[0.2, 0.2]));
        let c = path("M 0 0 C 0 0.1 0.2 0.1 0.2 0 Z");
        assert_eq!(c.last(), Some(&[0.0, 0.0]));
        assert!((c[8][0] - 0.1).abs() < 1e-5 && (c[8][1] - 0.075).abs() < 1e-5);
        let mid = along(&[[0.0, 0.0], [0.2, 0.0], [0.2, 0.2]], 0.75);
        assert!((mid[0] - 0.2).abs() < 1e-5 && (mid[1] - 0.1).abs() < 1e-5);
    }

    #[test]
    fn an_act_goes_and_comes_back() {
        let mut a = Act {
            change: Change::Size([2.0, 2.0]),
            start: 1.0,
            len: 1.0,
            ease: [0.5, 0.5],
            back: true,
            times: 2.0,
            ..Act::default()
        };
        let at = |a: &Act, now: f32| {
            let mut p = Pose::default();
            a.apply(&mut p, now);
            p.size[0]
        };
        assert_eq!(a.end(), 5.0);
        for (t, want) in [
            (0.5, 1.0),
            (1.5, 1.5),
            (2.0, 2.0),
            (2.5, 1.5),
            (4.0, 2.0),
            (6.0, 1.0),
        ] {
            assert!((at(&a, t) - want).abs() < 1e-3, "{t}: {}", at(&a, t));
        }
        (a.back, a.stays, a.times) = (false, true, 1.0);
        assert_eq!(at(&a, 9.0), 2.0);
    }

    fn emphasis(attrs: &str, inner: &str) -> (Vec<Act>, Vec<Paint>) {
        let xml = format!(
            r#"<p:x xmlns:p="p" xmlns:a="a"><p:sp><p:nvSpPr><p:cNvPr id="2"/></p:nvSpPr><p:txBody><a:p><a:r><a:t>1234567890</a:t></a:r></a:p></p:txBody></p:sp><p:cTn presetClass="emph" {attrs}>{inner}</p:cTn></p:x>"#
        );
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let e = doc.descendants().find(|n| n.has_attribute("presetClass"));
        read(e.unwrap(), 1.0, true)
    }

    fn set(attr: &str, ctn: &str, to: &str) -> String {
        format!(
            r#"<p:set><p:cBhvr><p:cTn {ctn}/><p:tgtEl><p:spTgt spid="2"/></p:tgtEl><p:attrNameLst><p:attrName>{attr}</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="{to}"/></p:to></p:set>"#
        )
    }

    #[test]
    fn reads_see_through_and_other_letters() {
        let forever = r#"dur="indefinite""#;
        let (a, p) = emphasis("", &set("style.opacity", forever, "0.25"));
        assert!(p.is_empty() && a[0].stays && a[0].change == Change::Alpha(0.25));
        let (a, _) = emphasis("", &set("style.opacity", r#"dur="2000""#, "0.25"));
        assert!(!a[0].stays && (a[0].end() - 3.0).abs() < 1e-5, "{a:?}");
        let (_, p) = emphasis("", &set("style.fontWeight", forever, "bold"));
        assert!(p[0].place == Place::Bold && p[0].color == "1" && p[0].stays && !p[0].letters);
        let letters = r#"<p:iterate type="lt"><p:tmAbs val="100"/></p:iterate>"#;
        let line = set("style.textDecorationUnderline", forever, "true");
        let (_, p) = emphasis("", &format!("{letters}{line}"));
        assert!(p[0].place == Place::Underline && p[0].letters);
        assert!((p[0].len - 1.0).abs() < 1e-5, "ten letters: {p:?}");
        assert!(emphasis("", &set("style.visibility", forever, "visible"))
            .1
            .is_empty());
    }

    #[test]
    fn an_effect_repeated_as_a_whole_keeps_its_order() {
        let turn = |by: i32, wait: u32| {
            format!(
                r#"<p:animRot by="{by}"><p:cBhvr><p:cTn dur="1000" fill="hold"><p:stCondLst><p:cond delay="{wait}"/></p:stCondLst></p:cTn></p:cBhvr></p:animRot>"#
            )
        };
        let end = r#"<p:endCondLst><p:cond evt="onNext"/></p:endCondLst>"#;
        let both = turn(600_000, 0) + &turn(-600_000, 1000);
        let (a, _) = emphasis(r#"repeatCount="indefinite""#, &(both.clone() + end));
        let at = |a: &[Act], now: f32| {
            let mut p = Pose::default();
            for a in a {
                a.apply(&mut p, now);
            }
            p.turn
        };
        assert!(a.iter().all(|a| a.endless() && a.till_next && !a.stays));
        for round in [0.0, 2.0, 200.0] {
            for (t, want) in [(1.5, 5.0), (2.5, 5.0), (2.0, 10.0), (2.75, 2.5)] {
                let got = at(&a, round + t);
                assert!((got - want).abs() < 1e-2, "{round} {t}: {got}");
            }
        }
        // Three times, then as it was.
        let (a, _) = emphasis(r#"repeatCount="3000""#, &both);
        assert!((at(&a, 6.5) - 5.0).abs() < 1e-3);
        assert!(at(&a, 7.5).abs() < 1e-3);
        assert_eq!(a[1].end(), 7.0);
    }

    #[test]
    fn a_shape_in_its_new_place_and_colour() {
        let xml = r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:sp><p:nvSpPr><p:cNvPr id="2" name="A"/></p:nvSpPr><p:spPr><a:xfrm><a:off x="100" y="100"/><a:ext cx="200" cy="100"/></a:xfrm><a:prstGeom prst="rect"/><a:noFill/></p:spPr><p:txBody><a:bodyPr/><a:p><a:r><a:rPr sz="2000"/><a:t>x</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#;
        let look = Look {
            pose: Pose {
                at: [0.1, 0.0],
                size: [2.0, 2.0],
                turn: 90.0,
                alpha: 1.0,
            },
            marks: [Some(true), None, Some(true)],
            fill: Some("<a:srgbClr val=\"FF0000\"/>".into()),
            text: Some("<a:srgbClr val=\"00FF00\"/>".into()),
            line: Some("<a:srgbClr val=\"0000FF\"/>".into()),
        };
        let t = Target {
            spid: "2".into(),
            paras: None,
        };
        let out = styled(xml, &[(t, look)], (1000, 500)).unwrap();
        roxmltree::Document::parse(&out).unwrap();
        for s in [
            r#"<a:xfrm rot="5400000">"#,
            r#"<a:off x="100" y="50"/>"#,
            r#"<a:ext cx="400" cy="200"/>"#,
            r#"sz="4000""#,
            "FF0000",
            "00FF00",
            "0000FF",
            r#" b="1""#,
            r#" u="sng""#,
        ] {
            assert!(out.contains(s), "{s} in {out}");
        }
        assert!(!out.contains("noFill"), "{out}");
    }
}
