//! Shapes as pictures of their own. LibreOffice only draws whole slides, so the copy of the
//! presentation (`builds::expand`) gets more pages at its end: each shape that moves alone, once
//! on black and once on white (the difference of the two is how see-through it is, `deck.rs`),
//! and slides without their shapes. Here: which pages those are, and how their slides are made.

use crate::acts::{styled, Act, Change, Paint};
use crate::builds::{
    apply, hide_paragraph, named, prefix_of, qname, rewrite, start_tag_end, Target, FILLS,
};
use crate::motion::{Dir, Mask, Mover, ObjFx};
use std::collections::HashMap;
use std::ops::Range;

/// More shapes than this on one of the slides: a fade instead of Morph.
const MAX_SHAPES: usize = 60;

/// A click whose shapes move. Pages count from the first page after the slides.
#[derive(Clone, Debug, PartialEq)]
pub struct BuildPlan {
    /// The slide without what moves (none: the step before is that already).
    pub base: Option<usize>,
    /// `Mover::pic` is the page of the shape on black; the one on white follows.
    pub movers: Vec<Mover>,
    pub len: f32,
}

impl BuildPlan {
    /// Something goes on moving afterwards.
    pub fn endless(&self) -> bool {
        self.movers.iter().any(|m| m.acts.iter().any(Act::endless))
    }
}

/// A shape on one of the two slides of a Morph.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Side {
    /// Its page (on black; the one on white follows).
    pub page: usize,
    /// Its box on the slide as the file says it, in parts of the slide.
    pub frame: Option<[f32; 4]>,
    /// The page has the shape in another place, so that all of it shows: this far away.
    pub shift: [f32; 2],
    /// It does not fit on a page: the picture is cut off.
    pub cut_off: bool,
    /// Degrees; the page has it upright.
    pub turn: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ShapePlan {
    /// On both slides; `same`: only its place is another.
    Both {
        old: Side,
        new: Side,
        same: bool,
    },
    Goes(Side),
    Comes(Side),
}

/// The Morph from the slide before (as it is after its last click) to a slide.
#[derive(Clone, Debug, PartialEq)]
pub struct MorphPlan {
    /// Pages with the backgrounds of the two slides (the same one when they are alike).
    pub from: usize,
    pub to: usize,
    pub shapes: Vec<ShapePlan>,
}

/// The extra pages while they are collected: a slide's part and its new text.
#[derive(Default)]
pub struct Pages(pub Vec<(String, String)>);

impl Pages {
    pub fn add(&mut self, part: &str, xml: String) -> usize {
        self.0.push((part.to_string(), xml));
        self.0.len() - 1
    }

    /// A shape on black, then on white.
    fn add_shape(&mut self, part: &str, xml: &str, s: &Alone) -> Result<usize, String> {
        let black = alone(xml, s, "000000")?;
        let white = alone(xml, s, "FFFFFF")?;
        let n = self.add(part, black);
        self.add(part, white);
        Ok(n)
    }
}

const SHAPES: &[&str] = &[
    "sp",
    "pic",
    "grpSp",
    "graphicFrame",
    "cxnSp",
    "contentPart",
    "AlternateContent",
];

fn is_shape(n: &roxmltree::Node) -> bool {
    n.is_element() && SHAPES.contains(&n.tag_name().name())
}

fn shape_tree<'a, 'i>(doc: &'a roxmltree::Document<'i>) -> Option<roxmltree::Node<'a, 'i>> {
    doc.descendants()
        .find(|n| n.tag_name().name() == "spTree" && n.is_element())
}

/// The shape with this id (or what is around it, for one in `mc:AlternateContent`).
fn shape<'a, 'i>(doc: &'a roxmltree::Document<'i>, spid: &str) -> Option<roxmltree::Node<'a, 'i>> {
    crate::builds::shape(doc, spid)
}

/// One shape of a slide, for a page of its own.
struct Alone<'a> {
    spid: &'a str,
    /// Only these paragraphs, without the shape around them.
    paras: Option<(u32, u32)>,
    hidden: &'a [Target],
    /// Upright, whatever the file says.
    upright: bool,
    /// Put here instead (EMU).
    off: Option<(i64, i64)>,
}

/// The attribute taken out of a start tag.
pub(crate) fn without_attr(tag: &str, name: &str) -> String {
    let key = format!(" {name}=\"");
    match tag.find(&key) {
        Some(i) => match tag[i + key.len()..].find('"') {
            Some(e) => format!("{}{}", &tag[..i], &tag[i + key.len() + e + 1..]),
            None => tag.to_string(),
        },
        None => tag.to_string(),
    }
}

/// Edits that leave only the slide's own shapes, on a plain background.
fn blank(
    xml: &str,
    doc: &roxmltree::Document,
    back: &str,
) -> Result<Vec<(Range<usize>, String)>, String> {
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    if let Some(t) = doc.descendants().find(|n| n.tag_name().name() == "timing") {
        edits.push((t.range(), String::new()));
    }
    // Nothing from the layout and the master.
    let root = doc.root_element();
    let r = root.range().start..start_tag_end(xml, root);
    let tag = without_attr(&xml[r.clone()], "showMasterSp");
    let tag = format!("{} showMasterSp=\"0\">", tag.trim_end_matches('>'));
    edits.push((r, tag));
    // A plain background.
    let c_sld = named(root, "cSld").ok_or("no slide in it")?;
    let p = prefix_of(xml, c_sld);
    let bg = format!(
        "<{0}><{1}><LA:solidFill xmlns:LA=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><LA:srgbClr val=\"{back}\"/></LA:solidFill></{1}></{0}>",
        qname(&p, "bg"),
        qname(&p, "bgPr"),
    );
    match named(c_sld, "bg") {
        Some(b) => edits.push((b.range(), bg)),
        None => {
            let at = start_tag_end(xml, c_sld);
            edits.push((at..at, bg));
        }
    }
    Ok(edits)
}

/// Only these shapes of a slide, on a plain background.
fn only(xml: &str, keep: &[String], back: &str) -> Result<String, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let mut edits = blank(xml, &doc, back)?;
    let tree = shape_tree(&doc).ok_or("no shapes in it")?;
    for k in tree.children().filter(is_shape) {
        if !id_of(k).is_some_and(|i| keep.iter().any(|x| x == i)) {
            edits.push((k.range(), String::new()));
        }
    }
    Ok(apply(xml, edits))
}

fn id_of<'a>(n: roxmltree::Node<'a, '_>) -> Option<&'a str> {
    n.descendants()
        .find(|d| d.tag_name().name() == "cNvPr")?
        .attribute("id")
}

fn alone(xml: &str, s: &Alone, back: &str) -> Result<String, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let mut edits = blank(xml, &doc, back)?;
    let target = shape(&doc, s.spid).ok_or("the shape is not there")?;
    // Everything beside it, up to the slide.
    let mut n = target;
    while let Some(parent) = n.parent().filter(|p| p.is_element()) {
        for k in parent.children().filter(is_shape).filter(|k| *k != n) {
            edits.push((k.range(), String::new()));
        }
        if parent.tag_name().name() == "spTree" {
            break;
        }
        n = parent;
    }
    if let Some(body) = named(target, "txBody") {
        for (i, para) in body
            .children()
            .filter(|c| c.tag_name().name() == "p")
            .enumerate()
        {
            let i = i as u32;
            let within = |r: &(u32, u32)| i >= r.0 && i <= r.1;
            let gone = s
                .hidden
                .iter()
                .filter(|t| t.spid == s.spid)
                .filter_map(|t| t.paras.as_ref())
                .any(within);
            let shown = match &s.paras {
                Some(r) => within(r),
                None => !gone,
            };
            if !shown {
                hide_paragraph(xml, para, &mut edits);
            }
        }
    }
    if s.paras.is_some() {
        // The shape itself is there already.
        if let Some(pr) = named(target, "spPr") {
            let mut remove = FILLS.to_vec();
            remove.extend(["ln", "effectLst", "effectDag", "scene3d", "sp3d"]);
            let none = "<LA:noFill xmlns:LA=\"http://schemas.openxmlformats.org/drawingml/2006/main\"/><LA:ln xmlns:LA=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><LA:noFill/></LA:ln>";
            edits.push(rewrite(
                xml,
                pr,
                &remove,
                none,
                &["xfrm", "prstGeom", "custGeom"],
                &[],
                false,
            ));
        }
    } else if let Some(x) = xfrm(target) {
        if s.upright {
            let r = x.range().start..start_tag_end(xml, x);
            edits.push((r.clone(), without_attr(&xml[r], "rot")));
        }
        if let (Some((ox, oy)), Some(off)) = (s.off, named(x, "off")) {
            let name = qname(&prefix_of(xml, off), "off");
            edits.push((off.range(), format!("<{name} x=\"{ox}\" y=\"{oy}\"/>")));
        }
    }
    Ok(apply(xml, edits))
}

/// The slide with only its background (and what the layout and the master put there).
fn bare(xml: &str) -> Result<String, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    if let Some(t) = doc.descendants().find(|n| n.tag_name().name() == "timing") {
        edits.push((t.range(), String::new()));
    }
    let tree = shape_tree(&doc).ok_or("no shapes in it")?;
    for k in tree.children().filter(is_shape) {
        edits.push((k.range(), String::new()));
    }
    Ok(apply(xml, edits))
}

pub(crate) fn xfrm<'a, 'i>(shape: roxmltree::Node<'a, 'i>) -> Option<roxmltree::Node<'a, 'i>> {
    match shape.tag_name().name() {
        "graphicFrame" => named(shape, "xfrm"),
        "grpSp" => named(named(shape, "grpSpPr")?, "xfrm"),
        "sp" | "pic" | "cxnSp" => named(named(shape, "spPr")?, "xfrm"),
        _ => None,
    }
}

// ---------------------------------------------------------------- clicks

/// The pages for the clicks of a slide, one entry for each; none for a click that needs no
/// motion (things only appear or fade, all at once).
pub fn plan_builds(
    part: &str,
    xml: &str,
    b: &crate::builds::Builds,
    size: (u64, u64),
    pages: &mut Pages,
) -> Vec<Option<BuildPlan>> {
    (0..b.steps())
        .map(|k| {
            let click = &b.clicks[k];
            let running = !b.running_at(k).is_empty();
            if !click.moves() && !running {
                return None;
            }
            let alone = click.acts.is_empty() && click.paints.is_empty();
            let simple = alone && !running && b.veils_at(k).is_empty();
            let before = pages.0.len();
            // As the clicks before left the shapes.
            let now = styled(xml, &b.looks_at(k), size).ok()?;
            let r = if simple {
                plan_click(part, &now, b, k, pages)
            } else {
                plan_acts(part, xml, &now, b, k, size, pages)
            };
            if r.is_none() {
                pages.0.truncate(before);
            }
            r
        })
        .collect()
}

fn plan_click(
    part: &str,
    xml: &str,
    b: &crate::builds::Builds,
    k: usize,
    pages: &mut Pages,
) -> Option<BuildPlan> {
    let click = b.clicks.get(k)?;
    // The same shape twice in a click: no single picture shows that.
    for (i, e) in click.effects.iter().enumerate() {
        let again = |o: &crate::builds::Effect| o.target.spid == e.target.spid;
        let twice = click
            .effects
            .iter()
            .skip(i + 1)
            .filter(|o| again(o))
            .any(|o| o.target == e.target || o.target.paras.is_none() || e.target.paras.is_none());
        if twice {
            return None;
        }
    }
    let hidden = b.hidden_at(k);
    let after = b.hidden_at(k + 1);
    let mut movers = Vec::new();
    for e in &click.effects {
        // Coming though it is there, or going though it is not: nothing to see.
        if hidden.contains(&e.target) != e.entr {
            continue;
        }
        let others: Vec<Target> = if e.entr { &after } else { &hidden }
            .iter()
            .filter(|t| t.spid == e.target.spid)
            .cloned()
            .collect();
        let page = pages
            .add_shape(
                part,
                xml,
                &Alone {
                    spid: &e.target.spid,
                    paras: e.target.paras,
                    hidden: &others,
                    upright: false,
                    off: None,
                },
            )
            .ok()?;
        movers.push(Mover {
            pic: page,
            fx: e.fx,
            entr: e.entr,
            start: e.start,
            len: e.len,
            ..Mover::default()
        });
    }
    if movers.is_empty() {
        return None;
    }
    let base = if click.effects.iter().any(|e| !e.entr) {
        let mut gone = hidden;
        for e in click.effects.iter().filter(|e| !e.entr) {
            if !gone.contains(&e.target) {
                gone.push(e.target.clone());
            }
        }
        let xml = crate::builds::variant(xml, &gone).ok()?;
        Some(pages.add(part, xml))
    } else {
        None
    };
    Some(BuildPlan {
        base,
        movers,
        len: click.len(),
    })
}

/// Letters take other room when they are bold: the picture before goes where the new one comes.
fn other_letters(old: &mut Mover, new: &mut Mover, paints: &[&Paint], filled: bool) {
    let start = paints.iter().map(|p| p.start).fold(f32::MAX, f32::min);
    let start = start.max(0.02);
    let len = |f: fn(&&&Paint) -> bool| {
        let v = paints.iter().filter(f).map(|p| p.len);
        v.fold(0.0, f32::max)
    };
    let letters = len(|p| p.letters);
    if letters > 0.0 {
        for m in [&mut *old, &mut *new] {
            m.fx = ObjFx::Mask(Mask::Wipe(Dir::Right));
            (m.start, m.len) = (start, letters);
        }
        if filled {
            // A little later, so that the shape has no gap at the edge.
            old.start += letters * 0.15;
        }
        old.entr = false;
        return;
    }
    let gone = |start: f32, len: f32, stays: bool| Act {
        change: Change::Hide,
        start,
        len,
        stays,
        ..Act::default()
    };
    (new.fx, new.start, new.len) = (ObjFx::Stay, 0.0, 0.0);
    new.acts.push(gone(-1.0, start + 1.0, false));
    if paints.iter().all(|p| p.stays) {
        old.acts.push(gone(start, 0.001, true));
    } else {
        let len = len(|_| true).max(0.05);
        old.acts.push(gone(start, len, false));
        new.acts.push(gone(start + len, 0.001, true));
    }
}

/// More pictures than this of what lies over the moving shapes: the last one takes the rest.
const MAX_OVER: usize = 6;

/// A click with motion paths or emphasis, or with things see-through or in motion: shapes that are there already move, each in its place
/// in the pile. `xml` is the slide as in the file, `now` as it is before the click.
fn plan_acts(
    part: &str,
    xml: &str,
    now: &str,
    b: &crate::builds::Builds,
    k: usize,
    size: (u64, u64),
    pages: &mut Pages,
) -> Option<BuildPlan> {
    let click = b.clicks.get(k)?;
    let hidden = b.hidden_at(k);
    let after = b.hidden_at(k + 1);
    let mut targets: Vec<&Target> = Vec::new();
    let of_effects = click.effects.iter().map(|e| &e.target);
    let of_paints = click.paints.iter().map(|(t, _)| t);
    let (running, veils) = (b.running_at(k), b.veils_at(k));
    for t in of_effects
        .chain(running.iter().map(|(t, _)| t))
        .chain(veils.iter().map(|(t, _)| t))
        .chain(click.acts.iter().map(|(t, _)| t))
        .chain(of_paints)
    {
        if !targets.contains(&t) {
            targets.push(t);
        }
    }
    // A shape and some of its text at once: no single picture shows that.
    for (i, t) in targets.iter().enumerate() {
        let mut others = targets.iter().skip(i + 1).filter(|o| o.spid == t.spid);
        if others.any(|o| o.paras.is_none() || t.paras.is_none()) {
            return None;
        }
    }
    let doc = roxmltree::Document::parse(now).ok()?;
    let top: Vec<roxmltree::Node> = shape_tree(&doc)?.children().filter(is_shape).collect();
    let level = |t: &Target| {
        let n = shape(&doc, &t.spid)?;
        top.iter()
            .position(|s| *s == n || n.ancestors().any(|a| a == *s))
    };
    let colored = if click.paints.is_empty() {
        None
    } else {
        Some(styled(xml, &b.looks(k, k + 1), size).ok()?)
    };
    let (w, h) = (size.0.max(1) as f64, size.1.max(1) as f64);
    let mut movers: Vec<(usize, Mover)> = Vec::new();
    let mut gone = hidden.clone();
    for t in targets {
        let mut effects = click.effects.iter().filter(|e| e.target == *t);
        let effect = effects.next();
        if effects.next().is_some() {
            return None;
        }
        // Coming though it is there, or going though it is not: only what else it does.
        let there = !hidden.contains(t);
        let effect = effect.filter(|e| there != e.entr);
        if !there && effect.is_none() {
            continue;
        }
        let Some(z) = level(t) else { continue };
        if there {
            gone.push(t.clone());
        }
        // Its box, and where the page has it: all of it shows there.
        let node = shape(&doc, &t.spid)?;
        let mut off = None;
        let mut shift = [0.0; 2];
        let mut about = None;
        let frame = xfrm(node).and_then(|x| {
            let v = |c: &str, a: &str| named(x, c)?.attribute(a)?.parse::<f64>().ok();
            Some([
                v("off", "x")?,
                v("off", "y")?,
                v("ext", "cx")?,
                v("ext", "cy")?,
            ])
        });
        // One in a group has other measures.
        if let Some([x, y, cx, cy]) = frame.filter(|_| top.contains(&node)) {
            let mut at = (x, y);
            let outside = x < 0.0 || y < 0.0 || x + cx > w || y + cy > h;
            if outside && cx <= w && cy <= h && t.paras.is_none() {
                at = (((w - cx) / 2.0).round(), ((h - cy) / 2.0).round());
                off = Some((at.0 as i64, at.1 as i64));
                shift = [((x - at.0) / w) as f32, ((y - at.1) / h) as f32];
            }
            about = Some([
                ((at.0 + cx / 2.0) / w) as f32,
                ((at.1 + cy / 2.0) / h) as f32,
            ]);
        }
        // The ways count from the place in the file.
        let was = b
            .looks_at(k)
            .iter()
            .find(|(o, _)| o == t)
            .map_or([0.0; 2], |(_, l)| l.pose.at);
        let mut acts: Vec<Act> = running
            .iter()
            .chain(&click.acts)
            .filter(|(o, _)| o == t)
            .map(|(_, a)| a.clone())
            .collect();
        acts.sort_by(|a, b| {
            (a.from == 0, a.start)
                .partial_cmp(&(b.from == 0, b.start))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        if let Some((_, a)) = veils.iter().find(|(o, _)| o == t) {
            // As it is already.
            let veil = Act {
                change: Change::Alpha(*a),
                start: -1.0,
                stays: true,
                ..Act::default()
            };
            acts.insert(0, veil);
        }
        for a in &mut acts {
            if let Change::Path(points) = &mut a.change {
                for p in points {
                    *p = [p[0] - was[0], p[1] - was[1]];
                }
            }
        }
        let others: Vec<Target> = if there { &hidden } else { &after }
            .iter()
            .filter(|o| o.spid == t.spid)
            .cloned()
            .collect();
        let alone = Alone {
            spid: &t.spid,
            paras: t.paras,
            hidden: &others,
            upright: false,
            off,
        };
        let mut one = Mover {
            pic: pages.add_shape(part, now, &alone).ok()?,
            fx: effect.map_or(ObjFx::Stay, |e| e.fx),
            entr: effect.is_none_or(|e| e.entr),
            start: effect.map_or(0.0, |e| e.start),
            len: effect.map_or(0.0, |e| e.len),
            acts,
            shift,
            about,
        };
        let paints: Vec<&Paint> = (click.paints.iter())
            .filter(|(o, _)| o == t)
            .map(|(_, p)| p)
            .collect();
        let new = match (paints.first(), colored.as_ref()) {
            (Some(p), Some(xml)) => {
                let mut new = Mover {
                    pic: pages.add_shape(part, xml, &alone).ok()?,
                    fx: ObjFx::Fade,
                    entr: true,
                    start: p.start,
                    len: p.len,
                    ..one.clone()
                };
                if paints.iter().any(|p| p.place.mark()) {
                    // Some for good and some not, or while it comes: no two pictures show that.
                    if effect.is_some() || paints.iter().any(|o| o.stays != p.stays) {
                        return None;
                    }
                    other_letters(&mut one, &mut new, &paints, t.paras.is_none());
                }
                Some(new)
            }
            _ => None,
        };
        movers.push((z, one));
        movers.extend(new.map(|m| (z, m)));
    }
    movers.sort_by_key(|(z, _)| *z);
    let lowest = movers.first()?.0;
    // What lies over them, in pictures of its own.
    let whole = |id: &str| gone.iter().any(|t| t.paras.is_none() && t.spid == id);
    let film = |n: &roxmltree::Node| {
        // A video goes on playing on the slide below.
        n.descendants()
            .any(|d| matches!(d.tag_name().name(), "videoFile" | "audioFile"))
    };
    let mut layers: Vec<(usize, Vec<String>)> = Vec::new();
    for (z, n) in top.iter().enumerate().skip(lowest) {
        let Some(id) = id_of(*n).filter(|id| !whole(id) && !film(n)) else {
            continue;
        };
        // A mover between this one and the picture before: a new picture.
        let apart = |from: usize| movers.iter().any(|(m, _)| *m >= from && *m < z);
        if z == lowest {
            // Its own text moves, it stays below.
            continue;
        }
        let room = layers.len() < MAX_OVER;
        match layers.last_mut() {
            Some((from, ids)) if !apart(*from) => ids.push(id.to_string()),
            _ if room => layers.push((z, vec![id.to_string()])),
            Some((from, ids)) => {
                *from = z;
                ids.push(id.to_string());
            }
            None => {}
        }
    }
    let seen = crate::builds::variant(now, &gone).ok()?;
    let mut base = gone;
    for (z, ids) in &layers {
        let black = only(&seen, ids, "000000").ok()?;
        let white = only(&seen, ids, "FFFFFF").ok()?;
        let pic = pages.add(part, black);
        pages.add(part, white);
        movers.push((
            *z,
            Mover {
                pic,
                fx: ObjFx::Stay,
                entr: true,
                ..Mover::default()
            },
        ));
        base.extend(ids.iter().map(|id| Target {
            spid: id.clone(),
            paras: None,
        }));
    }
    // The picture of a pile goes below a mover on the same level (its own paragraphs).
    movers.sort_by_key(|(z, m)| (*z, !(m.fx == ObjFx::Stay && m.acts.is_empty())));
    let xml = crate::builds::variant(now, &base).ok()?;
    let movers: Vec<Mover> = movers.into_iter().map(|(_, m)| m).collect();
    let ends = movers.iter().map(|m| m.start + m.len);
    Some(BuildPlan {
        base: Some(pages.add(part, xml)),
        len: ends.fold(click.len(), f32::max),
        movers,
    })
}

// ---------------------------------------------------------------- Morph

/// What a slide is made of, as Morph needs it.
struct Thing {
    spid: String,
    name: String,
    creation: Option<String>,
    kind: String,
    text: String,
    picture: Option<String>,
    /// The shape's text in the file without its place, name and number.
    look: String,
    frame: Option<[f64; 4]>,
    turn: f32,
}

/// A slide for a Morph.
pub struct Slide<'a> {
    pub part: &'a str,
    pub xml: &'a str,
    /// Relationships: id and target.
    pub rels: &'a HashMap<String, String>,
    /// Not to see (before the first or after the last click).
    pub hidden: Vec<Target>,
}

fn things(s: &Slide) -> Option<Vec<Thing>> {
    let doc = roxmltree::Document::parse(s.xml).ok()?;
    let mut out = Vec::new();
    for n in shape_tree(&doc)?.children().filter(is_shape) {
        let Some(c) = n.descendants().find(|d| d.tag_name().name() == "cNvPr") else {
            continue;
        };
        let spid = c.attribute("id")?.to_string();
        if s.hidden.iter().any(|t| t.paras.is_none() && t.spid == spid) {
            continue;
        }
        let creation = c
            .descendants()
            .find(|d| d.tag_name().name() == "creationId")
            .and_then(|d| d.attributes().find(|a| a.name() == "id"))
            .map(|a| a.value().to_string());
        let text: String = n
            .descendants()
            .filter(|d| d.tag_name().name() == "t")
            .filter_map(|d| d.text())
            .collect();
        let picture = n
            .descendants()
            .find(|d| d.tag_name().name() == "blip")
            .and_then(|d| d.attributes().find(|a| a.name() == "embed"))
            .and_then(|a| s.rels.get(a.value()))
            .cloned();
        let x = xfrm(n);
        let num =
            |tag: &str, a: &str| -> Option<f64> { named(x?, tag)?.attribute(a)?.parse().ok() };
        let frame = (|| {
            let (x, y) = (num("off", "x")?, num("off", "y")?);
            Some([x, y, x + num("ext", "cx")?, y + num("ext", "cy")?])
        })();
        let turn = x
            .and_then(|x| x.attribute("rot"))
            .and_then(|r| r.parse::<f32>().ok())
            .map_or(0.0, |r| r / 60_000.0);
        // Without what does not change the look.
        let r = n.range();
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        for d in n.descendants().filter(|d| d.is_element()) {
            let name = d.tag_name().name();
            let own = x == Some(d) || (name.starts_with("nv") && d.parent() == Some(n));
            if own && !(name == "xfrm" && d.attribute("flipH").is_some()) {
                edits.push((
                    d.range().start - r.start..d.range().end - r.start,
                    String::new(),
                ));
            }
        }
        let mut look = apply(&s.xml[r], edits);
        let mut ids: Vec<_> = s.rels.iter().collect();
        ids.sort_by_key(|(id, _)| std::cmp::Reverse(id.len()));
        for (id, target) in ids {
            look = look.replace(&format!("\"{id}\""), &format!("\"{target}\""));
        }
        for a in [
            " dirty=\"0\"",
            " dirty=\"1\"",
            " err=\"1\"",
            " smtClean=\"0\"",
        ] {
            look = look.replace(a, "");
        }
        if let Some(ph) = n.descendants().find(|d| d.tag_name().name() == "ph") {
            look.push_str(&s.xml[ph.range()]);
        }
        for t in s.hidden.iter().filter(|t| t.spid == spid) {
            look.push_str(&format!("{:?}", t.paras));
        }
        out.push(Thing {
            spid,
            name: c.attribute("name").unwrap_or_default().to_string(),
            creation,
            kind: n.tag_name().name().to_string(),
            text,
            picture,
            look,
            frame,
            turn,
        });
    }
    Some(out)
}

/// Which shape becomes which, as PowerPoint pairs them: names that begin with `!!`, then what is
/// the same shape on a copied slide, then the same picture or text.
fn pairs(a: &[Thing], b: &[Thing]) -> Vec<Option<usize>> {
    let forced = |t: &Thing| t.name.starts_with("!!");
    type Rule = fn(&Thing, &Thing) -> bool;
    let rules: [Rule; 6] = [
        |x, y| x.name.starts_with("!!") && x.name == y.name,
        |x, y| x.kind == y.kind && x.creation.is_some() && x.creation == y.creation,
        |x, y| x.kind == y.kind && x.picture.is_some() && x.picture == y.picture,
        |x, y| x.kind == y.kind && !x.text.trim().is_empty() && x.text == y.text,
        |x, y| x.kind == y.kind && x.look == y.look,
        |x, y| {
            let empty = |t: &Thing| t.text.trim().is_empty() && t.picture.is_none();
            x.kind == y.kind && x.name == y.name && empty(x) && empty(y)
        },
    ];
    let mut out: Vec<Option<usize>> = vec![None; b.len()];
    let mut taken = vec![false; a.len()];
    for (n, rule) in rules.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            if out[j].is_some() || (n > 0 && forced(y)) {
                continue;
            }
            let hit = a
                .iter()
                .enumerate()
                .position(|(i, x)| !taken[i] && (n == 0 || !forced(x)) && rule(x, y));
            if let Some(i) = hit {
                taken[i] = true;
                out[j] = Some(i);
            }
        }
    }
    out
}

fn side(
    s: &Slide,
    t: &Thing,
    upright: bool,
    size: (u64, u64),
    pages: &mut Pages,
) -> Result<Side, String> {
    let (w, h) = (size.0.max(1) as f64, size.1.max(1) as f64);
    let mut off = None;
    let mut shift = [0.0; 2];
    let mut cut_off = false;
    if let Some(f) = t.frame {
        let outside = f[0] < 0.0 || f[1] < 0.0 || f[2] > w || f[3] > h;
        cut_off = f[2] - f[0] > w || f[3] - f[1] > h;
        // One larger than the slide stays: the page then has the part that is on the slide.
        if outside && !cut_off && (upright || t.turn == 0.0) {
            // Into the middle of the page, where all of it shows.
            let at = ((w - (f[2] - f[0])) / 2.0, (h - (f[3] - f[1])) / 2.0);
            off = Some((at.0.round() as i64, at.1.round() as i64));
            shift = [((f[0] - at.0) / w) as f32, ((f[1] - at.1) / h) as f32];
        }
    }
    let page = pages.add_shape(
        s.part,
        s.xml,
        &Alone {
            spid: &t.spid,
            paras: None,
            hidden: &s.hidden,
            upright,
            off,
        },
    )?;
    Ok(Side {
        page,
        frame: t
            .frame
            .map(|f| [f[0] / w, f[1] / h, f[2] / w, f[3] / h].map(|v| v as f32)),
        shift,
        cut_off,
        turn: if upright { t.turn } else { 0.0 },
    })
}

/// The pages for a Morph from slide `a` to slide `b`; none when it can't be done.
pub fn plan_morph(a: &Slide, b: &Slide, size: (u64, u64), pages: &mut Pages) -> Option<MorphPlan> {
    let (old, new) = (things(a)?, things(b)?);
    if old.len() > MAX_SHAPES || new.len() > MAX_SHAPES {
        return None;
    }
    let before = pages.0.len();
    let r = morph_pages(a, b, &old, &new, size, pages);
    if r.is_err() {
        pages.0.truncate(before);
    }
    r.ok()
}

fn morph_pages(
    a: &Slide,
    b: &Slide,
    old: &[Thing],
    new: &[Thing],
    size: (u64, u64),
    pages: &mut Pages,
) -> Result<MorphPlan, String> {
    let from = pages.add(a.part, bare(a.xml)?);
    let layout = |s: &Slide| {
        let mut v: Vec<&String> = s
            .rels
            .values()
            .filter(|t| t.contains("slideLayout"))
            .collect();
        v.sort();
        v.first().map(|s| s.to_string())
    };
    let back = |s: &Slide| -> Option<String> {
        let doc = roxmltree::Document::parse(s.xml).ok()?;
        let root = doc.root_element();
        let mut t = root.attribute("showMasterSp").unwrap_or("1").to_string();
        if let Some(bg) = named(named(root, "cSld")?, "bg") {
            // A picture in it may be another one under the same number.
            let x = &s.xml[bg.range()];
            if x.contains("blip") {
                return None;
            }
            t.push_str(x);
        }
        if let Some(m) = named(root, "clrMapOvr") {
            t.push_str(&s.xml[m.range()]);
        }
        Some(t)
    };
    let alike = layout(a) == layout(b) && back(a).is_some() && back(a) == back(b);
    let to = if alike {
        from
    } else {
        pages.add(b.part, bare(b.xml)?)
    };
    let pair = pairs(old, new);
    let mut shapes: Vec<(Option<usize>, ShapePlan)> = Vec::new();
    for (y, p) in new.iter().zip(&pair) {
        shapes.push(match p.and_then(|i| old.get(i)) {
            Some(x) => {
                let turns = (x.turn - y.turn).abs() > 0.01;
                let resized = match (x.frame, y.frame) {
                    (Some(f), Some(g)) => {
                        let d = |i: usize, j: usize| (f[i] - f[j]) - (g[i] - g[j]);
                        d(2, 0).abs() > 2.0 || d(3, 1).abs() > 2.0
                    }
                    (None, None) => false,
                    _ => true,
                };
                // Text in a box of another size breaks elsewhere.
                let same = x.look == y.look && !(resized && !x.text.trim().is_empty());
                let o = side(a, x, turns, size, pages)?;
                let n = side(b, y, turns, size, pages)?;
                (
                    *p,
                    ShapePlan::Both {
                        old: o,
                        new: n,
                        same,
                    },
                )
            }
            None => (None, ShapePlan::Comes(side(b, y, false, size, pages)?)),
        });
    }
    // What goes keeps its place in the pile: after the shape that was below it.
    for (i, x) in old.iter().enumerate() {
        if pair.contains(&Some(i)) {
            continue;
        }
        let at = (0..i)
            .rev()
            .find_map(|below| shapes.iter().position(|(o, _)| *o == Some(below)))
            .map_or(0, |p| p + 1);
        shapes.insert(
            at,
            (Some(i), ShapePlan::Goes(side(a, x, false, size, pages)?)),
        );
    }
    Ok(MorphPlan {
        from,
        to,
        shapes: shapes.into_iter().map(|(_, s)| s).collect(),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn sp(id: u32, name: &str, x: i64, rot: i32, text: &str) -> String {
        format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm rot="{rot}"><a:off x="{x}" y="100"/><a:ext cx="200" cy="100"/></a:xfrm><a:prstGeom prst="rect"/></p:spPr><p:txBody><a:bodyPr/><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>"#
        )
    }

    fn slide(shapes: &str) -> String {
        format!(
            r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr/><p:grpSpPr/>{shapes}</p:spTree></p:cSld></p:sld>"#
        )
    }

    #[test]
    fn a_shape_alone() {
        let xml = slide(&(sp(2, "A", 0, 60_000, "eins") + &sp(3, "B", 300, 0, "zwei")));
        let out = alone(
            &xml,
            &Alone {
                spid: "2",
                paras: None,
                hidden: &[],
                upright: true,
                off: Some((7, 8)),
            },
            "FFFFFF",
        )
        .unwrap();
        roxmltree::Document::parse(&out).unwrap();
        assert!(out.contains("eins") && !out.contains("zwei"), "{out}");
        assert!(out.contains(r#"showMasterSp="0""#));
        assert!(!out.contains("rot="), "{out}");
        assert!(out.contains(r#"<a:off x="7" y="8"/>"#), "{out}");
        assert!(out.contains(r#"val="FFFFFF""#));
    }

    #[test]
    fn a_paragraph_alone_has_no_shape_around_it() {
        let xml = slide(&sp(2, "A", 0, 0, "eins"));
        let out = alone(
            &xml,
            &Alone {
                spid: "2",
                paras: Some((1, 1)),
                hidden: &[],
                upright: false,
                off: None,
            },
            "000000",
        )
        .unwrap();
        roxmltree::Document::parse(&out).unwrap();
        assert!(out.contains("noFill"));
        assert!(
            out.contains(r#"<a:alpha val="0"/>"#),
            "the other one: {out}"
        );
    }

    #[test]
    fn morph_pairs_shapes() {
        let rels = HashMap::new();
        let a = slide(
            &(sp(2, "Title", 0, 0, "Hallo")
                + &sp(3, "!!x", 100, 0, "alt")
                + &sp(4, "Old", 0, 0, "geht")),
        );
        let b = slide(
            &(sp(9, "Text", 5000, 0, "Hallo")
                + &sp(7, "!!x", 100, 5_400_000, "neu")
                + &sp(8, "New", 0, 0, "kommt")),
        );
        let s = |xml| Slide {
            part: "p",
            xml,
            rels: &rels,
            hidden: Vec::new(),
        };
        let mut pages = Pages::default();
        let m = plan_morph(&s(&a), &s(&b), (1000, 500), &mut pages).unwrap();
        assert_eq!(m.from, m.to, "the same background");
        assert_eq!(m.shapes.len(), 4);
        let ShapePlan::Both { old, new, same } = &m.shapes[0] else {
            panic!("{:?}", m.shapes);
        };
        assert!(*same, "only moved");
        assert_eq!(old.shift, [0.0, 0.0]);
        assert!(new.shift[0] > 4.0, "from outside the slide: {new:?}");
        let ShapePlan::Both { new, same, .. } = &m.shapes[1] else {
            panic!("{:?}", m.shapes);
        };
        assert!(!same && (new.turn - 90.0).abs() < 1e-3);
        assert!(matches!(m.shapes[2], ShapePlan::Goes(_)));
        assert!(matches!(m.shapes[3], ShapePlan::Comes(_)));
        for (_, xml) in &pages.0 {
            roxmltree::Document::parse(xml).unwrap();
        }
    }
}
