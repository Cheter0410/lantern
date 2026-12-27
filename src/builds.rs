//! Builds: shapes and bullet points that come (or go) one click after the
//! other, as PowerPoint's animations set them up. LibreOffice puts only the
//! finished slide into the PDF, so Lantern makes a copy of the presentation
//! with one slide for each step – shapes not there yet are left out, bullet
//! points not there yet are made invisible (so nothing else moves) – and
//! GO goes through the steps before the next slide.
//!
//! Shapes that fly in, zoom, wipe … get pictures of their own to move
//! (`layers.rs`); what only appears or fades needs none. The copy also has the
//! pages for Morph.

use crate::acts::{styled, Act, Paint};
use crate::layers::{plan_builds, plan_morph, BuildPlan, MorphPlan, Pages, Slide};
use crate::motion::{Dir, Mask, ObjFx, Outline};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::ops::Range;
use std::path::Path;

/// What an effect works on: a shape, or some of its paragraphs.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Target {
    pub spid: String,
    /// Paragraphs `st..=end` (from 0) of the shape's text.
    pub paras: Option<(u32, u32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub target: Target,
    /// Entrance (else exit).
    pub entr: bool,
    pub fx: ObjFx,
    /// Seconds after the click.
    pub start: f32,
    /// Seconds it takes.
    pub len: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Click {
    pub effects: Vec<Effect>,
    /// What shapes do that stay: motion paths, emphasis.
    pub acts: Vec<(Target, Act)>,
    pub paints: Vec<(Target, Paint)>,
    /// Seconds of the fade (0: at once).
    pub fade: f32,
    /// It runs by itself when the slide is there.
    pub auto: bool,
}

impl Click {
    /// Seconds until everything is in its place.
    pub fn len(&self) -> f32 {
        self.effects
            .iter()
            .map(|e| e.start + e.len)
            .chain(self.acts.iter().map(|(_, a)| a.end()))
            .chain(self.paints.iter().map(|(_, p)| p.start + p.len))
            .fold(0.05, f32::max)
    }

    /// More than a plain fade of the whole picture.
    pub fn moves(&self) -> bool {
        let still = |e: &Effect| matches!(e.fx, ObjFx::Appear | ObjFx::Fade);
        !self.acts.is_empty()
            || self.paints.iter().any(|(_, p)| p.letters || !p.stays)
            || self.effects.iter().any(|e| !still(e) || e.start > 0.02)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Builds {
    /// Effects that are over when the slide comes: things that only appear.
    pub auto: Vec<Effect>,
    /// One per click; the first may be what runs by itself (`Click::auto`).
    pub clicks: Vec<Click>,
}

pub(crate) fn named<'a, 'i>(
    n: roxmltree::Node<'a, 'i>,
    name: &str,
) -> Option<roxmltree::Node<'a, 'i>> {
    n.children().find(|c| c.tag_name().name() == name)
}

/// Longest wait and longest effect taken from a file, in seconds.
pub(crate) const MAX_WAIT: f32 = 60.0;

/// PowerPoint's number of an effect and its direction.
fn effect_of(preset: &str, sub: u32, filter: Option<&str>) -> ObjFx {
    // Where it comes from; things move the other way.
    let dir = match sub {
        1 => Dir::Down,
        2 => Dir::Left,
        8 => Dir::Right,
        9 => Dir::RightDown,
        3 => Dir::LeftDown,
        12 => Dir::RightUp,
        6 => Dir::LeftUp,
        _ => Dir::Up,
    };
    // 5 and 10 are upright and level, in the lower bits of the number.
    let vertical = sub & 0xF == 5;
    let mask = match preset {
        "1" => return ObjFx::Appear,
        // Fly In, Crawl In, Peek In, Rise Up.
        "2" | "7" | "12" => return ObjFx::Fly(dir),
        "26" | "37" | "42" => return ObjFx::Float(Dir::Up),
        "47" => return ObjFx::Float(Dir::Down),
        "23" => return ObjFx::Zoom { fade: false },
        "53" | "50" => return ObjFx::Zoom { fade: true },
        "31" | "49" => return ObjFx::Turn,
        "19" | "45" => return ObjFx::Swivel,
        "3" => Mask::Blinds { vertical },
        "4" => Mask::Grow(Outline::Box),
        "5" => Mask::Checker { vertical },
        "6" => Mask::Grow(Outline::Circle),
        "8" | "13" => Mask::Grow(Outline::Diamond),
        "9" => Mask::Dissolve,
        "14" => Mask::Bars { vertical },
        "16" => Mask::Split {
            vertical: filter.map_or(vertical, |f| f.contains("Vertical")),
            out: filter.is_some_and(|f| f.contains("out")),
        },
        "18" => Mask::Wipe(dir),
        "20" => Mask::Wheel(2),
        "21" => Mask::Wheel(sub.clamp(1, 8) as u8),
        "22" => Mask::Wipe(dir),
        _ => return ObjFx::Fade,
    };
    ObjFx::Mask(mask)
}

/// Milliseconds an animation waits for before it begins.
pub(crate) fn delay(ctn: roxmltree::Node) -> f32 {
    named(ctn, "stCondLst")
        .into_iter()
        .flat_map(|l| l.children())
        .filter_map(|c| c.attribute("delay")?.parse::<f32>().ok())
        .fold(0.0, f32::max)
}

/// The builds of a slide (`p:timing`, main sequence).
pub fn parse(doc: &roxmltree::Document) -> Builds {
    let mut b = Builds::default();
    let Some(main) = doc
        .descendants()
        .find(|n| n.tag_name().name() == "cTn" && n.attribute("nodeType") == Some("mainSeq"))
    else {
        return b;
    };
    let Some(list) = named(main, "childTnLst") else {
        return b;
    };
    for group in list.children().filter(|n| n.tag_name().name() == "par") {
        let Some(ctn) = named(group, "cTn") else {
            continue;
        };
        let conds: Vec<_> = named(ctn, "stCondLst")
            .map(|l| l.children().filter(|c| c.is_element()).collect())
            .unwrap_or_default();
        let click = conds
            .iter()
            .any(|c| c.attribute("delay") == Some("indefinite"))
            && !conds.iter().any(|c| c.attribute("evt") == Some("onBegin"));
        let mut effects = Vec::new();
        let (mut acts, mut paints) = (Vec::new(), Vec::new());
        let mut all_appear = true;
        let mut fade: f32 = 0.0;
        for e in ctn.descendants().filter(|n| {
            n.tag_name().name() == "cTn"
                && matches!(
                    n.attribute("presetClass"),
                    Some("entr" | "exit" | "emph" | "path")
                )
        }) {
            let Some(tgt) = e.descendants().find(|n| n.tag_name().name() == "spTgt") else {
                continue;
            };
            let Some(spid) = tgt.attribute("spid") else {
                continue;
            };
            let paras = tgt
                .descendants()
                .find(|n| n.tag_name().name() == "pRg")
                .and_then(|r| {
                    Some((
                        r.attribute("st")?.parse().ok()?,
                        r.attribute("end")?.parse().ok()?,
                    ))
                });
            // Its own wait and those of the groups around it.
            let start: f32 = e
                .ancestors()
                .take_while(|n| *n != ctn)
                .filter(|n| n.tag_name().name() == "cTn")
                .map(delay)
                .sum();
            if matches!(e.attribute("presetClass"), Some("emph" | "path")) {
                let begins = (start / 1000.0).clamp(0.0, MAX_WAIT);
                let target = Target {
                    spid: spid.to_string(),
                    paras,
                };
                let (a, p) = crate::acts::read(e, begins, paras.is_none());
                for p in &p {
                    all_appear = false;
                    fade = fade.max(p.len.clamp(0.2, 1.0));
                }
                if !a.is_empty() {
                    all_appear = false;
                    fade = fade.max(0.5);
                }
                acts.extend(a.into_iter().map(|a| (target.clone(), a)));
                paints.extend(p.into_iter().map(|p| (target.clone(), p)));
                continue;
            }
            // PowerPoint first makes the shape visible, with a `p:set` of 1 ms: that is not the
            // length of the effect.
            let len = e
                .descendants()
                .skip(1)
                .filter(|n| {
                    n.tag_name().name() == "cTn"
                        && !n.ancestors().any(|a| a.tag_name().name() == "set")
                })
                .filter_map(|n| Some(delay(n) + n.attribute("dur")?.parse::<f32>().ok()?))
                .fold(0.0, f32::max);
            let filter = e.descendants().find_map(|n| n.attribute("filter"));
            let sub = e
                .attribute("presetSubtype")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let fx = effect_of(e.attribute("presetID").unwrap_or_default(), sub, filter);
            let len = match fx {
                ObjFx::Appear => 0.001,
                _ if len > 1.0 => (len / 1000.0).clamp(0.05, MAX_WAIT),
                _ => 0.5,
            };
            effects.push(Effect {
                target: Target {
                    spid: spid.to_string(),
                    paras,
                },
                entr: e.attribute("presetClass") == Some("entr"),
                fx,
                start: (start / 1000.0).clamp(0.0, MAX_WAIT),
                len,
            });
            if e.attribute("presetID") != Some("1") {
                all_appear = false;
                fade = fade.max(len.clamp(0.2, 1.0));
            }
        }
        if effects.is_empty() && acts.is_empty() && paints.is_empty() {
            // Only video calls: nothing to show as a step.
            continue;
        }
        let fade = if all_appear { 0.0 } else { fade };
        if click || b.clicks.is_empty() {
            b.clicks.push(Click {
                effects,
                acts,
                paints,
                fade,
                auto: !click,
            });
        } else if let Some(last) = b.clicks.last_mut() {
            // After the click before (by itself): part of that step.
            let after = last.len();
            last.effects.extend(effects.into_iter().map(|mut e| {
                e.start = (e.start + after).min(MAX_WAIT);
                e
            }));
            last.acts.extend(acts.into_iter().map(|(t, mut a)| {
                a.start = (a.start + after).min(MAX_WAIT);
                (t, a)
            }));
            last.paints.extend(paints.into_iter().map(|(t, mut p)| {
                p.start = (p.start + after).min(MAX_WAIT);
                (t, p)
            }));
            last.fade = last.fade.max(fade);
        }
    }
    // What only appears, at once, is there with the slide.
    if b.clicks
        .first()
        .is_some_and(|c| c.auto && c.fade == 0.0 && !c.moves())
    {
        b.auto = b.clicks.remove(0).effects;
    }
    b
}

impl Builds {
    pub fn steps(&self) -> usize {
        self.clicks.len()
    }

    /// The targets not to see after `step` clicks.
    pub fn hidden_at(&self, step: usize) -> Vec<Target> {
        let all = self
            .auto
            .iter()
            .chain(self.clicks.iter().flat_map(|c| c.effects.iter()));
        // Before anything ran: hidden when its first effect brings it in.
        let mut seen: HashMap<&Target, bool> = HashMap::new();
        let mut order: Vec<&Target> = Vec::new();
        for e in all {
            if !seen.contains_key(&e.target) {
                seen.insert(&e.target, !e.entr);
                order.push(&e.target);
            }
        }
        let ran = self
            .auto
            .iter()
            .chain(self.clicks.iter().take(step).flat_map(|c| c.effects.iter()));
        for e in ran {
            seen.insert(&e.target, e.entr);
        }
        order
            .into_iter()
            .filter(|t| seen.get(t) == Some(&false))
            .cloned()
            .collect()
    }
}

// ---------------------------------------------------------------- a slide per step

/// Invisible text (the space it takes stays).
const CLEAR: &str =
    r#"<P:solidFill><P:srgbClr val="FFFFFF"><P:alpha val="0"/></P:srgbClr></P:solidFill>"#;
pub(crate) const FILLS: &[&str] = &[
    "noFill",
    "solidFill",
    "gradFill",
    "blipFill",
    "pattFill",
    "grpFill",
];
const BULLETS: &[&str] = &["buNone", "buAutoNum", "buChar", "buBlip"];

pub(crate) fn prefix_of(xml: &str, n: roxmltree::Node) -> String {
    let s = &xml[n.range()];
    let name: String = s[1..]
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '/' && *c != '>')
        .collect();
    name.split_once(':')
        .map(|(p, _)| p.to_string())
        .unwrap_or_default()
}

pub(crate) fn qname(prefix: &str, local: &str) -> String {
    if prefix.is_empty() {
        local.to_string()
    } else {
        format!("{prefix}:{local}")
    }
}

pub(crate) fn start_tag_end(xml: &str, n: roxmltree::Node) -> usize {
    let r = n.range();
    r.start + xml[r.clone()].find('>').map_or(0, |i| i + 1)
}

/// The element written again: children named in `remove` left out, `insert`
/// put after the last child named in `after`, else before the first named in
/// `before`, else at the start or the end.
pub(crate) fn rewrite(
    xml: &str,
    n: roxmltree::Node,
    remove: &[&str],
    insert: &str,
    after: &[&str],
    before: &[&str],
    at_end: bool,
) -> (Range<usize>, String) {
    let r = n.range();
    let p = prefix_of(xml, n);
    let end_tag = format!("</{}>", qname(&p, n.tag_name().name()));
    let kids: Vec<_> = n.children().filter(|c| c.is_element()).collect();
    let mut start = xml[r.start..start_tag_end(xml, n)].to_string();
    if kids.is_empty() && start.ends_with("/>") {
        start.truncate(start.len() - 2);
        start.push('>');
    }
    let keep: Vec<_> = kids
        .iter()
        .filter(|k| !remove.contains(&k.tag_name().name()))
        .collect();
    let pos = if let Some(i) = keep
        .iter()
        .rposition(|k| after.contains(&k.tag_name().name()))
    {
        i + 1
    } else if let Some(i) = keep
        .iter()
        .position(|k| before.contains(&k.tag_name().name()))
    {
        i
    } else if at_end {
        keep.len()
    } else {
        0
    };
    let mut out = start;
    for (i, k) in keep.iter().enumerate() {
        if i == pos {
            out.push_str(insert);
        }
        out.push_str(&xml[k.range()]);
    }
    if pos == keep.len() {
        out.push_str(insert);
    }
    out.push_str(&end_tag);
    (r, out)
}

/// Edits that make a paragraph invisible: its text clear, no bullet.
pub(crate) fn hide_paragraph(
    xml: &str,
    para: roxmltree::Node,
    edits: &mut Vec<(Range<usize>, String)>,
) {
    let a = prefix_of(xml, para);
    let clear = CLEAR.replace(
        "P:",
        &if a.is_empty() {
            String::new()
        } else {
            format!("{a}:")
        },
    );
    let bu_none = format!("<{}/>", qname(&a, "buNone"));
    match named(para, "pPr") {
        Some(ppr) => edits.push(rewrite(
            xml,
            ppr,
            BULLETS,
            &bu_none,
            &[],
            &["tabLst", "defRPr", "extLst"],
            true,
        )),
        None => {
            let at = start_tag_end(xml, para);
            let ppr = qname(&a, "pPr");
            edits.push((at..at, format!("<{ppr}>{bu_none}</{ppr}>")));
        }
    }
    for run in para.children().filter(|c| c.is_element()) {
        match run.tag_name().name() {
            "r" | "fld" | "br" => match named(run, "rPr") {
                Some(rpr) => edits.push(rewrite(xml, rpr, FILLS, &clear, &["ln"], &[], false)),
                None => {
                    let at = start_tag_end(xml, run);
                    let rpr = qname(&a, "rPr");
                    edits.push((at..at, format!("<{rpr}>{clear}</{rpr}>")));
                }
            },
            "endParaRPr" => edits.push(rewrite(xml, run, FILLS, &clear, &["ln"], &[], false)),
            _ => {}
        }
    }
}

/// The shape with this id. One inside mc:AlternateContent goes with its wrapper.
pub(crate) fn shape<'a, 'i>(
    doc: &'a roxmltree::Document<'i>,
    spid: &str,
) -> Option<roxmltree::Node<'a, 'i>> {
    let c = doc
        .descendants()
        .find(|n| n.tag_name().name() == "cNvPr" && n.attribute("id") == Some(spid))?;
    let s = c.parent()?.parent()?;
    match s.parent() {
        Some(p) if matches!(p.tag_name().name(), "Choice" | "Fallback") => p.parent(),
        _ => Some(s),
    }
}

/// The text with the edits made.
pub(crate) fn apply(xml: &str, mut edits: Vec<(Range<usize>, String)>) -> String {
    // Back to front; nested edits (a paragraph in a removed shape) are not made.
    edits.sort_by_key(|(r, _)| std::cmp::Reverse((r.start, r.end)));
    let mut out = xml.to_string();
    let mut floor = usize::MAX;
    for (r, s) in edits {
        if r.end > floor {
            continue;
        }
        out.replace_range(r.clone(), &s);
        floor = r.start;
    }
    out
}

/// The slide after `step` clicks.
/// `veiled`: what is see-through is left out (it is laid over the page when it is drawn).
fn page(
    xml: &str,
    b: &Builds,
    step: usize,
    size: (u64, u64),
    veiled: bool,
) -> Result<Vec<u8>, String> {
    let xml = styled(xml, &b.looks_at(step), size)?;
    let mut hidden = b.hidden_at(step);
    if veiled {
        hidden.extend(b.veils_at(step).into_iter().map(|(t, _)| t));
    }
    Ok(variant(&xml, &hidden)?.into_bytes())
}

/// The pages for what is see-through at a step: for each strength the slide with only the
/// shapes that have it.
fn veil_pages(
    part: &str,
    xml: &str,
    b: &Builds,
    step: usize,
    size: (u64, u64),
    pages: &mut Pages,
) -> Result<Vec<(usize, f32)>, String> {
    let veils = b.veils_at(step);
    let mut strengths: Vec<f32> = Vec::new();
    for (_, a) in veils.iter().filter(|(_, a)| *a > 0.001) {
        if !strengths.contains(a) {
            strengths.push(*a);
        }
    }
    if strengths.is_empty() {
        return Ok(Vec::new());
    }
    let xml = styled(xml, &b.looks_at(step), size)?;
    let mut out = Vec::new();
    for s in strengths {
        let mut hidden = b.hidden_at(step);
        hidden.extend(
            veils
                .iter()
                .filter(|(_, a)| *a != s)
                .map(|(t, _)| t.clone()),
        );
        out.push((pages.add(part, variant(&xml, &hidden)?), s));
    }
    Ok(out)
}

/// The slide with `hidden` left out or invisible, without its animations.
pub fn variant(xml: &str, hidden: &[Target]) -> Result<String, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    if let Some(t) = doc.descendants().find(|n| n.tag_name().name() == "timing") {
        edits.push((t.range(), String::new()));
    }
    let gone: Vec<&str> = hidden
        .iter()
        .filter(|t| t.paras.is_none())
        .map(|t| t.spid.as_str())
        .collect();
    for spid in &gone {
        if let Some(s) = shape(&doc, spid) {
            edits.push((s.range(), String::new()));
        }
    }
    for t in hidden {
        let Some((st, end)) = t.paras else { continue };
        if gone.contains(&t.spid.as_str()) {
            continue;
        }
        let Some(body) = shape(&doc, &t.spid).and_then(|s| named(s, "txBody")) else {
            continue;
        };
        for (i, para) in body
            .children()
            .filter(|c| c.tag_name().name() == "p")
            .enumerate()
        {
            let i = i as u32;
            if i >= st && i <= end {
                hide_paragraph(xml, para, &mut edits);
            }
        }
    }
    Ok(apply(xml, edits))
}

// ---------------------------------------------------------------- the copy

const SLIDE_TYPE: &str = "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";
const SLIDE_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide";

fn text(files: &[(String, Vec<u8>)], name: &str) -> Option<String> {
    files
        .iter()
        .find(|(n, _)| n == name)
        .and_then(|(_, b)| String::from_utf8(b.clone()).ok())
}

fn put(files: &mut Vec<(String, Vec<u8>)>, name: &str, data: Vec<u8>) {
    match files.iter_mut().find(|(n, _)| n == name) {
        Some(f) => f.1 = data,
        None => files.push((name.to_string(), data)),
    }
}

/// The entry of a new slide in the list of slides, made from another one.
fn slide_entry(old: &str, old_rid: &str, rid: &str, id: u64) -> String {
    let old_id = roxmltree::Document::parse(&format!("<x xmlns:r=\"r\" xmlns:p=\"p\">{old}</x>"))
        .ok()
        .and_then(|d| {
            d.descendants()
                .find(|n| n.tag_name().name() == "sldId")
                .and_then(|n| {
                    n.attributes()
                        .find(|a| a.name() == "id" && a.namespace().is_none())
                        .map(|a| a.value().to_string())
                })
        })
        .unwrap_or_default();
    old.replacen(&format!("\"{old_rid}\""), &format!("\"{rid}\""), 1)
        .replacen(&format!(" id=\"{old_id}\""), &format!(" id=\"{id}\""), 1)
}

/// The copies share the notes page with the slide: that link is left out.
fn without_notes(rels: String) -> String {
    let edits = match roxmltree::Document::parse(&rels) {
        Ok(d) => d
            .descendants()
            .filter(|n| {
                n.tag_name().name() == "Relationship"
                    && n.attribute("Type")
                        .is_some_and(|t| t.ends_with("/notesSlide"))
            })
            .map(|n| (n.range(), String::new()))
            .collect(),
        Err(_) => Vec::new(),
    };
    apply(&rels, edits)
}

/// The targets of a part's relationships.
fn targets(rels: &str) -> HashMap<String, String> {
    let Ok(d) = roxmltree::Document::parse(rels) else {
        return HashMap::new();
    };
    d.descendants()
        .filter(|n| n.tag_name().name() == "Relationship")
        .filter_map(|n| Some((n.attribute("Id")?.into(), n.attribute("Target")?.into())))
        .collect()
}

struct Seen {
    part: String,
    xml: String,
    rels: HashMap<String, String>,
    hidden: Vec<Target>,
}

impl Seen {
    fn slide(&self) -> Slide<'_> {
        Slide {
            part: &self.part,
            xml: &self.xml,
            rels: &self.rels,
            hidden: self.hidden.clone(),
        }
    }
}

/// For a page: the pages that have its see-through shapes too, and how much of them shows.
pub type Veils = HashMap<usize, Vec<(usize, f32)>>;

/// What the copy of the presentation holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Copy {
    /// Each slide in the order of the presentation (hidden ones too).
    pub slides: Vec<SlidePlan>,
    /// Pages after those of the slides, for things that move.
    pub extra: usize,
    /// Pages of the PDF with something see-through on them.
    pub veils: Veils,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SlidePlan {
    pub steps: usize,
    /// What is see-through at a step: extra pages (`veil_pages`).
    veils: Vec<(usize, Vec<(usize, f32)>)>,
    /// The motion of each step (none: a fade).
    pub builds: Vec<Option<BuildPlan>>,
    pub morph: Option<MorphPlan>,
}

/// More pages than this for moving things: the rest fades.
const MAX_EXTRA: usize = 600;

/// A slide needs pages in the copy: builds, or Morph.
pub fn needs_copy(s: &crate::pptx::SlideInfo) -> bool {
    !s.hidden && (!s.builds.is_empty() || s.transition.is_morph())
}

/// Write a copy of the presentation with a slide for each build step, and after all slides the
/// pages for what moves (`motion`; else everything fades).
pub fn expand(pptx: &Path, to: &Path, motion: bool) -> Result<Copy, String> {
    let file = std::fs::File::open(pptx).map_err(|e| format!("{}: {e}", pptx.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
        if f.is_dir() {
            continue;
        }
        let mut b = Vec::new();
        f.read_to_end(&mut b).map_err(|e| e.to_string())?;
        files.push((f.name().to_string(), b));
    }
    let pres_name = "ppt/presentation.xml";
    let rels_name = "ppt/_rels/presentation.xml.rels";
    let mut pres = text(&files, pres_name).ok_or("presentation.xml is missing")?;
    let mut pres_rels = text(&files, rels_name).ok_or("presentation.xml.rels is missing")?;
    let mut types = text(&files, "[Content_Types].xml").ok_or("[Content_Types].xml is missing")?;

    // Slide parts in order: (sldId source text, r:id, part).
    let order: Vec<(Range<usize>, String, String)> = {
        let doc = roxmltree::Document::parse(&pres).map_err(|e| e.to_string())?;
        let rdoc = roxmltree::Document::parse(&pres_rels).map_err(|e| e.to_string())?;
        let target: HashMap<&str, &str> = rdoc
            .descendants()
            .filter(|n| n.tag_name().name() == "Relationship")
            .filter_map(|n| Some((n.attribute("Id")?, n.attribute("Target")?)))
            .collect();
        doc.descendants()
            .filter(|n| n.tag_name().name() == "sldId")
            .filter_map(|n| {
                let rid = n
                    .attributes()
                    .find(|a| a.name() == "id" && a.namespace().is_some())?
                    .value()
                    .to_string();
                let t = target.get(rid.as_str())?;
                let part = t
                    .strip_prefix('/')
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("ppt/{t}"));
                Some((n.range(), rid, part))
            })
            .collect()
    };
    let mut next_id: u64 = {
        let doc = roxmltree::Document::parse(&pres).map_err(|e| e.to_string())?;
        doc.descendants()
            .filter(|n| n.tag_name().name() == "sldId")
            .filter_map(|n| {
                n.attributes()
                    .find(|a| a.name() == "id" && a.namespace().is_none())?
                    .value()
                    .parse()
                    .ok()
            })
            .max()
            .unwrap_or(255)
            + 1
    };
    let mut plans: Vec<SlidePlan> = Vec::new();
    let mut pages = Pages::default();
    let size = {
        let doc = roxmltree::Document::parse(&pres).map_err(|e| e.to_string())?;
        crate::pptx::slide_size(&doc)
    };
    // The slide before, for Morph: part, text, relationships, and what is hidden at its end.
    let mut before: Option<Seen> = None;
    // Where each slide begins in the PDF, and its number in `plans`.
    let mut starts: Vec<(usize, usize)> = Vec::new();
    let mut page_no = 0;
    let mut new_ids: Vec<(Range<usize>, String)> = Vec::new();
    let mut new_rels = String::new();
    let mut new_types = String::new();
    let mut n = 0;
    for (range, rid, part) in &order {
        let Some(xml) = text(&files, part) else {
            plans.push(SlidePlan::default());
            continue;
        };
        let doc = roxmltree::Document::parse(&xml).map_err(|e| format!("{part}: {e}"))?;
        let hidden = doc
            .root_element()
            .attribute("show")
            .is_some_and(|v| matches!(v, "0" | "false"));
        if hidden {
            plans.push(SlidePlan::default());
            continue;
        }
        let b = parse(&doc);
        let own = targets(&text(&files, &crate::pptx::rels_of(part)).unwrap_or_default());
        let xml = if b
            .clicks
            .iter()
            .any(|c| (c.acts.iter()).any(|(_, a)| a.stays || a.endless()))
        {
            // What the layout says about the shapes that move.
            let other = |part: &str, rels: &HashMap<String, String>, what: &str| {
                let t = rels.values().find(|t| t.contains(what))?;
                Some(crate::pptx::resolve(part, t))
            };
            let layout = other(part, &own, "slideLayouts/");
            let master = layout.as_ref().and_then(|l| {
                let rels = targets(&text(&files, &crate::pptx::rels_of(l))?);
                other(l, &rels, "slideMasters/")
            });
            let of = |p: Option<String>| p.and_then(|p| text(&files, &p));
            let (layout, master) = (of(layout), of(master));
            crate::acts::placed(&xml, &b, layout.as_deref(), master.as_deref())
        } else {
            xml.clone()
        };
        let mut plan = SlidePlan {
            steps: b.steps(),
            ..SlidePlan::default()
        };
        starts.push((page_no, plans.len()));
        page_no += b.steps() + 1;
        let now = Seen {
            part: part.clone(),
            rels: own,
            hidden: b.hidden_at(b.steps()),
            xml: styled(&xml, &b.looks_at(b.steps()), size)?,
        };
        if motion && pages.0.len() < MAX_EXTRA {
            if let Some(a) = before
                .as_ref()
                .filter(|_| crate::pptx::transition(&doc).is_morph())
            {
                let new = Slide {
                    hidden: b.hidden_at(0),
                    xml: &xml,
                    ..now.slide()
                };
                plan.morph = plan_morph(&a.slide(), &new, size, &mut pages);
            }
            plan.builds = plan_builds(part, &xml, &b, size, &mut pages);
            for k in 1..=b.steps() {
                let v = veil_pages(part, &xml, &b, k, size, &mut pages)?;
                if !b.veils_at(k).is_empty() {
                    plan.veils.push((k, v));
                }
            }
        }
        let veiled = |k: usize| plan.veils.iter().any(|(s, _)| *s == k);
        let veiled: Vec<bool> = (0..=b.steps()).map(veiled).collect();
        plan.builds.resize(b.steps(), None);
        plans.push(plan);
        // Morph knows no see-through shapes: the slide after them fades.
        before = b.veils_at(b.steps()).is_empty().then_some(now);
        if b.steps() == 0 {
            continue;
        }
        put(&mut files, part, page(&xml, &b, 0, size, false)?);
        let stem = part.trim_end_matches(".xml");
        let rels = text(&files, &crate::pptx::rels_of(part)).unwrap_or_default();
        let rels = without_notes(rels);
        let id_text = &pres[range.clone()];
        let mut insert = String::new();
        for (k, veiled) in veiled.into_iter().enumerate().skip(1) {
            n += 1;
            let new_part = format!("{stem}-build{k}.xml");
            put(&mut files, &new_part, page(&xml, &b, k, size, veiled)?);
            put(
                &mut files,
                &crate::pptx::rels_of(&new_part),
                rels.clone().into_bytes(),
            );
            let new_rid = format!("rIdLanternBuild{n}");
            let rel_target = new_part.strip_prefix("ppt/").unwrap_or(&new_part);
            new_rels.push_str(&format!(
                r#"<Relationship Id="{new_rid}" Type="{SLIDE_REL}" Target="{rel_target}"/>"#
            ));
            new_types.push_str(&format!(
                r#"<Override PartName="/{new_part}" ContentType="{SLIDE_TYPE}"/>"#
            ));
            let entry = slide_entry(id_text, rid, &new_rid, next_id);
            next_id += 1;
            insert.push_str(&entry);
        }
        new_ids.push((range.end..range.end, insert));
    }
    // The pages for what moves, after the last slide.
    if let Some((range, rid, _)) = order.iter().max_by_key(|(r, _, _)| r.end) {
        let id_text = &pres[range.clone()];
        let mut insert = String::new();
        for (k, (part, xml)) in pages.0.iter().enumerate() {
            let new_part = format!("{}-lantern{k}.xml", part.trim_end_matches(".xml"));
            let rels = text(&files, &crate::pptx::rels_of(part)).unwrap_or_default();
            put(&mut files, &new_part, xml.clone().into_bytes());
            put(
                &mut files,
                &crate::pptx::rels_of(&new_part),
                without_notes(rels).into_bytes(),
            );
            n += 1;
            let new_rid = format!("rIdLanternBuild{n}");
            let rel_target = new_part.strip_prefix("ppt/").unwrap_or(&new_part);
            new_rels.push_str(&format!(
                r#"<Relationship Id="{new_rid}" Type="{SLIDE_REL}" Target="{rel_target}"/>"#
            ));
            new_types.push_str(&format!(
                r#"<Override PartName="/{new_part}" ContentType="{SLIDE_TYPE}"/>"#
            ));
            insert.push_str(&slide_entry(id_text, rid, &new_rid, next_id));
            next_id += 1;
        }
        match new_ids.iter_mut().find(|(r, _)| r.start == range.end) {
            Some((_, s)) => s.push_str(&insert),
            None => new_ids.push((range.end..range.end, insert)),
        }
    }
    let mut veils = Veils::new();
    for (first, n) in starts {
        for (k, v) in plans.get(n).into_iter().flat_map(|p| &p.veils) {
            let v = v.iter().map(|(p, a)| (page_no + p, *a)).collect();
            veils.insert(first + k, v);
        }
    }
    let copy = Copy {
        slides: plans,
        veils,
        extra: pages.0.len(),
    };
    if n == 0 {
        return Err("nothing moves in this presentation".into());
    }
    new_ids.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    for (r, s) in new_ids {
        pres.replace_range(r, &s);
    }
    let close = pres_rels
        .rfind("</Relationships>")
        .ok_or("presentation.xml.rels is broken")?;
    pres_rels.insert_str(close, &new_rels);
    let close = types
        .rfind("</Types>")
        .ok_or("[Content_Types].xml is broken")?;
    types.insert_str(close, &new_types);
    put(&mut files, pres_name, pres.into_bytes());
    put(&mut files, rels_name, pres_rels.into_bytes());
    put(&mut files, "[Content_Types].xml", types.into_bytes());

    let tmp = to.with_extension("part");
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let out = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let mut w = zip::ZipWriter::new(out);
    // The same content gives the same file (the PDF cache goes by it).
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());
    for (name, data) in &files {
        w.start_file(name.as_str(), opts)
            .map_err(|e| e.to_string())?;
        w.write_all(data).map_err(|e| e.to_string())?;
    }
    w.finish().map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, to).map_err(|e| e.to_string())?;
    Ok(copy)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// A slide: title (2), a picture (3) coming with the first click (fade),
    /// bullets (4) one by one with Appear, the picture going at the end.
    pub(crate) const SLIDE: &str = r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id="2" name="Title"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:p><a:r><a:t>Title</a:t></a:r></a:p></p:txBody></p:sp><p:sp><p:nvSpPr><p:cNvPr id="3" name="Box"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/></p:sp><p:sp><p:nvSpPr><p:cNvPr id="4" name="List"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:p><a:pPr><a:buChar char="•"/></a:pPr><a:r><a:rPr sz="2400"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:rPr><a:t>One</a:t></a:r></a:p><a:p><a:r><a:rPr lang="de"/><a:t>Two</a:t></a:r><a:endParaRPr/></a:p></p:txBody></p:sp></p:spTree></p:cSld><p:timing><p:tnLst><p:par><p:cTn id="1" nodeType="tmRoot"><p:childTnLst><p:seq><p:cTn id="2" nodeType="mainSeq"><p:childTnLst>
<p:par><p:cTn id="3"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="4"><p:childTnLst><p:par><p:cTn id="5" presetID="10" presetClass="entr" nodeType="clickEffect"><p:childTnLst><p:animEffect><p:cBhvr><p:cTn id="6" dur="700"/><p:tgtEl><p:spTgt spid="3"/></p:tgtEl></p:cBhvr></p:animEffect></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par>
<p:par><p:cTn id="7"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="8"><p:childTnLst><p:par><p:cTn id="9" presetID="1" presetClass="entr" nodeType="clickEffect"><p:childTnLst><p:set><p:cBhvr><p:cTn id="10" dur="1"/><p:tgtEl><p:spTgt spid="4"><p:txEl><p:pRg st="0" end="0"/></p:txEl></p:spTgt></p:tgtEl></p:cBhvr></p:set></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par>
<p:par><p:cTn id="11"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="12"><p:childTnLst><p:par><p:cTn id="13" presetID="1" presetClass="entr" nodeType="clickEffect"><p:childTnLst><p:set><p:cBhvr><p:cTn id="14" dur="1"/><p:tgtEl><p:spTgt spid="4"><p:txEl><p:pRg st="1" end="1"/></p:txEl></p:spTgt></p:tgtEl></p:cBhvr></p:set></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par>
<p:par><p:cTn id="15"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="16"><p:childTnLst><p:par><p:cTn id="17" presetID="10" presetClass="exit" nodeType="clickEffect"><p:childTnLst><p:animEffect><p:cBhvr><p:cTn id="18" dur="300"/><p:tgtEl><p:spTgt spid="3"/></p:tgtEl></p:cBhvr></p:animEffect></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par>
</p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing></p:sld>"#;

    fn t(spid: &str, paras: Option<(u32, u32)>) -> Target {
        Target {
            spid: spid.into(),
            paras,
        }
    }

    /// As PowerPoint writes a fade: made visible first (1 ms), then faded.
    #[test]
    fn a_fade_takes_its_own_time_not_that_of_becoming_visible() {
        let visible = r#"<p:set><p:cBhvr><p:cTn id="90" dur="1" fill="hold"/><p:tgtEl><p:spTgt spid="3"/></p:tgtEl></p:cBhvr></p:set>"#;
        let x = SLIDE.replacen("<p:animEffect>", &format!("{visible}<p:animEffect>"), 1);
        assert_ne!(x, SLIDE);
        let doc = roxmltree::Document::parse(&x).unwrap();
        let b = parse(&doc);
        assert!(
            (b.clicks[0].fade - 0.7).abs() < 1e-6,
            "{}",
            b.clicks[0].fade
        );
        assert_eq!(b.clicks[1].fade, 0.0, "Appear: at once");
    }

    #[test]
    fn reads_the_clicks() {
        let doc = roxmltree::Document::parse(SLIDE).unwrap();
        let b = parse(&doc);
        assert_eq!(b.steps(), 4);
        assert!((b.clicks[0].fade - 0.7).abs() < 1e-6);
        assert_eq!(b.clicks[1].fade, 0.0, "Appear: at once");
        assert_eq!(b.clicks[1].effects[0].target, t("4", Some((0, 0))));
        assert!(!b.clicks[3].effects[0].entr);
        assert_eq!(
            b.hidden_at(0),
            [t("3", None), t("4", Some((0, 0))), t("4", Some((1, 1)))]
        );
        assert_eq!(b.hidden_at(1), [t("4", Some((0, 0))), t("4", Some((1, 1)))]);
        assert_eq!(b.hidden_at(3), []);
        assert_eq!(b.hidden_at(4), [t("3", None)], "gone again");
    }

    #[test]
    fn video_calls_and_starts_by_themselves_are_no_steps() {
        let v = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/video.pptx"),
        )
        .unwrap();
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(v)).unwrap();
        let mut s = String::new();
        z.by_name("ppt/slides/slide2.xml")
            .unwrap()
            .read_to_string(&mut s)
            .unwrap();
        let b = parse(&roxmltree::Document::parse(&s).unwrap());
        assert_eq!(b.steps(), 0);
        let auto = SLIDE.replacen(
            r#"<p:cTn id="3"><p:stCondLst><p:cond delay="indefinite"/>"#,
            r#"<p:cTn id="3"><p:stCondLst><p:cond delay="indefinite"/><p:cond evt="onBegin" delay="0"/>"#,
            1,
        );
        let b = parse(&roxmltree::Document::parse(&auto).unwrap());
        assert_eq!(b.steps(), 4);
        assert!(b.clicks[0].auto, "the box comes by itself");
        assert_eq!(b.hidden_at(0).len(), 3);
        // What only appears is there with the slide.
        let at_once = auto.replacen(r#"presetID="10""#, r#"presetID="1""#, 1);
        let b = parse(&roxmltree::Document::parse(&at_once).unwrap());
        assert_eq!(b.steps(), 3);
        assert_eq!(b.hidden_at(0).len(), 2);
    }

    #[test]
    fn expands_a_presentation() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/builds.pptx");
        let to = std::env::temp_dir().join(format!("lantern-builds-{}.pptx", std::process::id()));
        let copy = expand(&src, &to, true).unwrap();
        let steps: Vec<_> = copy.slides.iter().map(|s| s.steps).collect();
        assert_eq!(
            (steps, copy.extra),
            (vec![0, 4, 0], 0),
            "only fades: no more pages"
        );
        let first = std::fs::read(&to).unwrap();
        // The same again gives the same bytes (the PDF cache goes by them).
        expand(&src, &to, true).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), first);
        let info = crate::pptx::read(&to).unwrap();
        assert_eq!(info.slides.len(), 7, "slide 2 five times");
        assert!(info.slides[1].title.contains("Agenda"));
        assert!(info.slides[5].title.contains("Agenda"));
        assert!(
            info.slides[6].notes.contains("Folie 3"),
            "{:?}",
            info.slides[6]
        );
        assert!(info.slides[3].notes.is_empty(), "notes stay with the slide");
        let _ = std::fs::remove_file(to);
    }

    #[test]
    fn effects_have_their_kind_direction_and_time() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/motion.pptx");
        let mut z = zip::ZipArchive::new(std::fs::File::open(src).unwrap()).unwrap();
        let mut s = String::new();
        z.by_name("ppt/slides/slide3.xml")
            .unwrap()
            .read_to_string(&mut s)
            .unwrap();
        let b = parse(&roxmltree::Document::parse(&s).unwrap());
        let got: Vec<Vec<(ObjFx, bool, f32, f32)>> = b
            .clicks
            .iter()
            .map(|c| {
                c.effects
                    .iter()
                    .map(|e| (e.fx, e.entr, e.start, e.len))
                    .collect()
            })
            .collect();
        assert_eq!(
            got,
            [
                vec![(ObjFx::Fly(Dir::Right), true, 0.0, 1.0)],
                vec![(ObjFx::Mask(Mask::Wipe(Dir::Right)), true, 0.0, 0.8)],
                vec![
                    (ObjFx::Float(Dir::Up), true, 0.0, 0.8),
                    (ObjFx::Fade, true, 0.8, 0.6)
                ],
                vec![
                    (ObjFx::Fly(Dir::Left), false, 0.0, 1.0),
                    (ObjFx::Zoom { fade: true }, true, 0.2, 1.0)
                ],
            ]
        );
    }

    #[test]
    fn a_slide_per_step() {
        let doc = roxmltree::Document::parse(SLIDE).unwrap();
        let b = parse(&doc);
        let v0 = variant(SLIDE, &b.hidden_at(0)).unwrap();
        let d = roxmltree::Document::parse(&v0).unwrap();
        assert!(!v0.contains("<p:timing"), "no animations in the copy");
        assert!(!v0.contains(r#"name="Box""#), "the box is not there yet");
        assert!(
            v0.contains(">One<") && v0.contains(">Two<"),
            "text keeps its place"
        );
        // Paragraph one: no bullet, clear text instead of red.
        let p1 = d
            .descendants()
            .filter(|n| n.tag_name().name() == "p")
            .nth(1)
            .unwrap();
        let s = &v0[p1.range()];
        assert!(s.contains("<a:buNone/>") && !s.contains("buChar"), "{s}");
        assert!(
            s.contains(r#"<a:alpha val="0"/>"#) && !s.contains("FF0000"),
            "{s}"
        );
        assert!(s.contains(r#"sz="2400""#), "{s}");
        let p2 = d
            .descendants()
            .filter(|n| n.tag_name().name() == "p")
            .nth(2)
            .unwrap();
        let s = &v0[p2.range()];
        assert!(s.starts_with("<a:p><a:pPr><a:buNone/></a:pPr>"), "{s}");
        assert!(s.contains(r#"<a:rPr lang="de"><a:solidFill>"#), "{s}");
        assert!(s.contains("<a:endParaRPr><a:solidFill>"), "{s}");
        let v3 = variant(SLIDE, &b.hidden_at(3)).unwrap();
        assert!(v3.contains(r#"name="Box""#) && !v3.contains("alpha"));
        assert!(v3.contains(r#"<a:buChar char="•"/>"#));
    }
}
