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
}

impl Default for Pose {
    fn default() -> Self {
        Pose {
            at: [0.0; 2],
            size: [1.0; 2],
            turn: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Along these points, in parts of the slide.
    Path(Vec<[f32; 2]>),
    Size([f32; 2]),
    Turn(f32),
    /// Gone for the second half of the time.
    Blink,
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
    pub times: f32,
    /// It stays as it is at the end.
    pub stays: bool,
}

impl Act {
    pub fn end(&self) -> f32 {
        self.start + self.once() * self.times
    }

    fn once(&self) -> f32 {
        self.len.max(0.001) * if self.back { 2.0 } else { 1.0 }
    }

    /// Change `p` as it is at `now`; false: not to see now.
    pub fn apply(&self, p: &mut Pose, now: f32) -> bool {
        let t = now - self.start;
        if t < 0.0 {
            return true;
        }
        let k = if t >= self.once() * self.times {
            if !self.stays {
                return true;
            }
            1.0
        } else {
            let k = (t % self.once()) / self.len.max(0.001);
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
            Change::Blink => return k < 0.5,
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
}

/// A new colour, for good.
#[derive(Clone, Debug, PartialEq)]
pub struct Paint {
    pub place: Place,
    /// The colour as the file has it (`<a:srgbClr …/>`).
    pub color: String,
    pub start: f32,
    pub len: f32,
}

/// What an emphasis or a motion path does. `start`: when it begins, in seconds after the click.
pub fn read(e: Node, start: f32, whole: bool) -> (Vec<Act>, Vec<Paint>) {
    let (mut acts, mut paints) = (Vec::new(), Vec::new());
    let blink = e.attribute("presetClass") == Some("emph") && e.attribute("presetID") == Some("35");
    let part = |v: Option<&str>| v.and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0) / 100_000.0;
    for b in e.descendants() {
        let kind = b.tag_name().name();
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
        let wait: f32 = ctn
            .ancestors()
            .take_while(|n| *n != e)
            .filter(|n| n.tag_name().name() == "cTn")
            .map(crate::builds::delay)
            .sum();
        let start = (start + wait / 1000.0).clamp(0.0, crate::builds::MAX_WAIT);
        let len = (ms / 1000.0).clamp(0.001, crate::builds::MAX_WAIT);
        // Without an end: once.
        let times = attr("repeatCount")
            .and_then(|r| r.parse::<f32>().ok())
            .map_or(1.0, |r| (r / 1000.0).clamp(0.1, 100.0));
        let (a, d) = (part(attr("accel")).clamp(0.0, 1.0), part(attr("decel")));
        let mut stays = !back && attr("fill") != Some("remove");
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
            stays,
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
}

pub type Looks = Vec<(Target, Look)>;

impl Builds {
    /// How the shapes look after `step` clicks, when it is not as in the file.
    pub fn looks_at(&self, step: usize) -> Looks {
        self.looks(step, step)
    }

    /// The places after `poses` clicks with the colours after `colors`.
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
                    a.apply(&mut of(&mut out, t).pose, f32::MAX);
                }
            }
            if k < colors {
                for (t, p) in &c.paints {
                    let look = of(&mut out, t);
                    let place = match p.place {
                        Place::Fill => &mut look.fill,
                        Place::Text => &mut look.text,
                        Place::Line => &mut look.line,
                    };
                    *place = Some(p.color.clone());
                }
            }
        }
        out.retain(|(_, l)| *l != Look::default());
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
        if let Some(c) = &look.text {
            edit(&mut xml, &|x, d, e| {
                let Some(body) = shape(d, &t.spid).and_then(|s| named(s, "txBody")) else {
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
                            e.push(run_with(x, run, &solid(c)));
                        }
                    }
                }
            })?;
        }
    }
    Ok(xml)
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
        if a.stays && !ids.contains(&t.spid.as_str()) {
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
            stays: false,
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

    #[test]
    fn a_shape_in_its_new_place_and_colour() {
        let xml = r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:sp><p:nvSpPr><p:cNvPr id="2" name="A"/></p:nvSpPr><p:spPr><a:xfrm><a:off x="100" y="100"/><a:ext cx="200" cy="100"/></a:xfrm><a:prstGeom prst="rect"/><a:noFill/></p:spPr><p:txBody><a:bodyPr/><a:p><a:r><a:rPr sz="2000"/><a:t>x</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#;
        let look = Look {
            pose: Pose {
                at: [0.1, 0.0],
                size: [2.0, 2.0],
                turn: 90.0,
            },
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
        ] {
            assert!(out.contains(s), "{s} in {out}");
        }
        assert!(!out.contains("noFill"), "{out}");
    }
}
