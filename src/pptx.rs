//! What Lantern reads from a .pptx itself (the pictures come from LibreOffice):
//! slide order, hidden slides, titles, speaker notes, transitions and videos.

use crate::layers::{BuildPlan, MorphPlan};
use crate::motion::{Dir, Fx, Outline};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SlideInfo {
    /// Which of the show's presentations it is in.
    pub part: usize,
    /// Number in the original presentation (1-based, hidden slides counted).
    pub number: usize,
    pub title: String,
    pub notes: String,
    /// All words on the slide (for the search).
    pub text: String,
    /// It goes on by itself after this many seconds (PowerPoint's "Advance slide after").
    pub advance: Option<f32>,
    pub hidden: bool,
    pub transition: Transition,
    /// The first video on the slide.
    pub video: Option<VideoInfo>,
    /// Build steps, one per click.
    pub builds: Vec<Build>,
    /// How the shapes move from the slide before (Morph).
    pub morph: Option<MorphPlan>,
}

/// A build step.
#[derive(Clone, Debug, PartialEq)]
pub struct Build {
    /// Seconds (0: at once).
    pub fade: f32,
    /// It runs by itself when the slide is there.
    pub auto: bool,
    /// How its shapes move (none: the picture fades).
    pub plan: Option<BuildPlan>,
}

/// Where a video's file is.
#[derive(Clone, Debug, PartialEq)]
pub enum MediaSource {
    /// Embedded in the .pptx (zip path, e.g. `ppt/media/media1.mp4`).
    Embedded(String),
    /// Linked file next to the presentation (or an absolute path).
    Linked(String),
}

/// A video on a slide, as PowerPoint set it up.
#[derive(Clone, Debug, PartialEq)]
pub struct VideoInfo {
    pub source: MediaSource,
    /// Name of the shape (usually the file name).
    pub name: String,
    /// Position on the slide: x, y, width, height as fractions of the slide.
    pub rect: [f32; 4],
    /// Starts by itself when the slide comes (else with a click / GO).
    pub auto: bool,
    /// Repeats until the slide changes.
    pub looped: bool,
    /// 0..1.
    pub volume: f32,
    /// A sound (audio clip), no picture to show.
    pub audio_only: bool,
}

/// How a slide appears.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Transition {
    #[default]
    Cut,
    Fade(f32),
    /// Another effect, and its seconds.
    Effect(Fx, f32),
}

impl Transition {
    pub fn is_morph(self) -> bool {
        matches!(self, Transition::Effect(Fx::Morph, _))
    }

    pub fn secs(self) -> f32 {
        match self {
            Transition::Cut => 0.0,
            Transition::Fade(s) | Transition::Effect(_, s) => s,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    /// Slide size in EMU (aspect ratio).
    pub size: (u64, u64),
    pub slides: Vec<SlideInfo>,
    /// Pages after those of the slides (`layers.rs`).
    pub extra: usize,
}

impl Info {
    /// Take over what the copy for LibreOffice holds.
    pub fn planned(&mut self, copy: crate::builds::Copy) {
        self.extra = copy.extra;
        for s in &mut self.slides {
            s.morph = None;
            for b in &mut s.builds {
                b.plan = None;
            }
        }
        if copy.slides.len() != self.slides.len() {
            return;
        }
        for (s, p) in self.slides.iter_mut().zip(copy.slides) {
            s.morph = p.morph;
            for (b, plan) in s.builds.iter_mut().zip(p.builds) {
                b.plan = plan;
            }
        }
    }

    /// The slides LibreOffice puts into the PDF (hidden ones are left out).
    pub fn visible(&self) -> Vec<SlideInfo> {
        self.slides.iter().filter(|s| !s.hidden).cloned().collect()
    }
}

struct Zip(zip::ZipArchive<std::fs::File>);

impl Zip {
    fn text(&mut self, name: &str) -> Option<String> {
        let mut f = self.0.by_name(name).ok()?;
        let mut s = String::new();
        f.read_to_string(&mut s).ok()?;
        Some(s)
    }
}

/// `ppt/slides/slide1.xml` -> `ppt/slides/_rels/slide1.xml.rels`
pub(crate) fn rels_of(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

/// Resolve a relationship target relative to the part it belongs to.
pub fn resolve(part: &str, target: &str) -> String {
    if let Some(t) = target.strip_prefix('/') {
        return t.to_string();
    }
    let mut segs: Vec<&str> = part.split('/').collect();
    segs.pop();
    for s in target.split('/') {
        match s {
            ".." => {
                segs.pop();
            }
            "." | "" => {}
            s => segs.push(s),
        }
    }
    segs.join("/")
}

/// Relationships of a part: id -> (type, resolved target).
fn rels(zip: &mut Zip, part: &str) -> HashMap<String, (String, String)> {
    let mut out = HashMap::new();
    let Some(xml) = zip.text(&rels_of(part)) else {
        return out;
    };
    let Ok(doc) = roxmltree::Document::parse(&xml) else {
        return out;
    };
    for n in doc
        .descendants()
        .filter(|n| n.tag_name().name() == "Relationship")
    {
        if let (Some(id), Some(ty), Some(t)) = (
            n.attribute("Id"),
            n.attribute("Type"),
            n.attribute("Target"),
        ) {
            let target = if n.attribute("TargetMode") == Some("External") {
                t.to_string()
            } else {
                resolve(part, t)
            };
            out.insert(id.to_string(), (ty.to_string(), target));
        }
    }
    out
}

fn attr_ns<'a>(n: &roxmltree::Node<'a, '_>, local: &str) -> Option<&'a str> {
    n.attributes()
        .find(|a| a.name() == local)
        .map(|a| a.value())
}

/// Text of the shapes with one of the placeholder types, paragraphs on lines.
fn placeholder_text(doc: &roxmltree::Document, types: &[&str]) -> String {
    let mut out: Vec<String> = Vec::new();
    for sp in doc.descendants().filter(|n| n.tag_name().name() == "sp") {
        let ph = sp.descendants().find(|n| n.tag_name().name() == "ph");
        let ty = ph.and_then(|p| p.attribute("type")).unwrap_or("body");
        if ph.is_none() || !types.contains(&ty) {
            continue;
        }
        for p in sp.descendants().filter(|n| n.tag_name().name() == "p") {
            let line: String = p
                .descendants()
                .filter(|n| n.tag_name().name() == "t")
                .filter_map(|n| n.text())
                .collect();
            if !line.trim().is_empty() {
                out.push(line.trim().to_string());
            }
        }
    }
    out.join("\n")
}

/// Which way a transition runs (`l`: to the left).
fn dir_of(s: Option<&str>, or: Dir) -> Dir {
    match s {
        Some("l") => Dir::Left,
        Some("r") => Dir::Right,
        Some("u") => Dir::Up,
        Some("d") => Dir::Down,
        Some("lu") => Dir::LeftUp,
        Some("ru") => Dir::RightUp,
        Some("ld") => Dir::LeftDown,
        Some("rd") => Dir::RightDown,
        _ => or,
    }
}

/// PowerPoint's effect, or the one nearest to it (those in space are played flat).
fn effect(n: roxmltree::Node) -> Fx {
    let dir = |or| dir_of(n.attribute("dir"), or);
    let vertical = |or| match n.attribute("dir").or(n.attribute("orient")) {
        Some("vert") => true,
        Some("horz") => false,
        _ => or,
    };
    let out = |or| match n.attribute("dir") {
        Some("out") => true,
        Some("in") => false,
        _ => or,
    };
    let spokes = || {
        n.attribute("spokes")
            .and_then(|s| s.parse::<u8>().ok())
            .unwrap_or(4)
            .clamp(1, 8)
    };
    let shape = |outline, out| Fx::Shape { outline, out };
    match n.tag_name().name() {
        "fade" if matches!(n.attribute("thruBlk"), Some("1" | "true")) => Fx::ThroughBlack,
        "push" | "pan" | "conveyor" | "ferris" | "gallery" | "prism" | "switch" | "flip" => {
            Fx::Push(dir(Dir::Left))
        }
        "wipe" => Fx::Wipe(dir(Dir::Left)),
        "strips" => Fx::Wipe(dir(Dir::LeftUp)),
        "cover" => Fx::Cover(dir(Dir::Left)),
        "pull" => Fx::Uncover(dir(Dir::Left)),
        "split" => Fx::Split {
            vertical: n.attribute("orient") == Some("vert"),
            out: out(true),
        },
        "doors" | "window" => Fx::Split {
            vertical: vertical(true),
            out: true,
        },
        "zoom" => shape(Outline::Box, out(true)),
        "circle" => shape(Outline::Circle, true),
        "diamond" | "plus" => shape(Outline::Diamond, true),
        "warp" | "flythrough" | "newsflash" => Fx::Zoom { out: out(false) },
        "dissolve" | "vortex" | "shred" | "glitter" | "honeycomb" | "ripple" => Fx::Dissolve,
        "blinds" | "comb" => Fx::Blinds {
            vertical: vertical(false),
        },
        "checker" => Fx::Checker {
            vertical: vertical(false),
        },
        "randomBar" => Fx::Bars {
            vertical: vertical(false),
        },
        "wheel" | "wheelReverse" => Fx::Wheel(spokes()),
        "wedge" => Fx::Wheel(2),
        "morph" => Fx::Morph,
        "prstTrans" => match n.attribute("prst") {
            Some("curtains") => Fx::Split {
                vertical: true,
                out: true,
            },
            Some("pageCurlSingle" | "pageCurlDouble" | "peelOff" | "airplane") => {
                Fx::Uncover(Dir::Left)
            }
            Some("wind" | "drape") => Fx::Wipe(Dir::Right),
            Some("fracture" | "crush") => Fx::Dissolve,
            _ => Fx::Fade,
        },
        _ => Fx::Fade,
    }
}

pub(crate) fn transition(doc: &roxmltree::Document) -> Transition {
    // PowerPoint writes the transition twice (new and old style) inside
    // mc:AlternateContent; the first one found carries the newest details.
    let Some(t) = doc
        .descendants()
        .find(|n| n.tag_name().name() == "transition")
    else {
        return Transition::Cut;
    };
    let fx = t
        .children()
        .find(|c| c.is_element() && !matches!(c.tag_name().name(), "sndAc" | "extLst"));
    let secs = attr_ns(&t, "dur")
        .and_then(|d| d.parse::<f32>().ok())
        .map(|ms| ms / 1000.0)
        .or_else(|| {
            attr_ns(&t, "spd").map(|s| match s {
                "slow" => 1.0,
                "med" => 0.75,
                _ => 0.5,
            })
        })
        .unwrap_or(0.7)
        .clamp(0.05, 10.0);
    match fx {
        None => Transition::Cut,
        Some(n) if n.tag_name().name() == "cut" => Transition::Cut,
        Some(n) => match effect(n) {
            Fx::Fade => Transition::Fade(secs),
            fx => Transition::Effect(fx, secs),
        },
    }
}

/// All text of a slide, a paragraph per line.
fn words(doc: &roxmltree::Document) -> String {
    let line = |p: roxmltree::Node| {
        p.descendants()
            .filter(|n| n.tag_name().name() == "t")
            .filter_map(|n| n.text())
            .collect::<String>()
    };
    let all = doc.descendants().filter(|n| n.tag_name().name() == "p");
    let lines: Vec<String> = all.map(line).filter(|l| !l.trim().is_empty()).collect();
    lines.join("\n")
}

/// Seconds after which PowerPoint shows the next slide by itself.
fn advance(doc: &roxmltree::Document) -> Option<f32> {
    let t = doc
        .descendants()
        .find(|n| n.tag_name().name() == "transition")?;
    let ms = t.attribute("advTm")?.parse::<f32>().ok()?;
    ms.is_finite().then_some((ms / 1000.0).clamp(0.0, 86_400.0))
}

/// The size of the slides in EMU.
pub(crate) fn slide_size(doc: &roxmltree::Document) -> (u64, u64) {
    doc.descendants()
        .find(|n| n.tag_name().name() == "sldSz")
        .and_then(|n| {
            Some((
                n.attribute("cx")?.parse().ok()?,
                n.attribute("cy")?.parse().ok()?,
            ))
        })
        .unwrap_or((12_192_000, 6_858_000))
}

fn has_tag(n: &roxmltree::Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name
}

/// `%20` in a link. What is no escape stays as it is.
fn unescape(s: &str) -> String {
    let hex = |b: Option<&u8>| b.and_then(|b| char::from(*b).to_digit(16));
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], hex(b.get(i + 1)), hex(b.get(i + 2))) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// The path of a linked file: `file:///Users/me/a%20b.mp4`, `file:///C:/a.mp4`, or a path.
fn link_path(target: &str) -> String {
    let Some(p) = target.strip_prefix("file://") else {
        return target.to_string();
    };
    let p = unescape(p.strip_prefix("localhost").unwrap_or(p));
    let b = p.as_bytes();
    // Windows: no slash in front of the drive letter.
    if b.len() > 2 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        return p[1..].to_string();
    }
    p
}

/// The first video on a slide (embedded or linked), with its playback
/// settings from the slide's timing.
fn video(
    sd: &roxmltree::Document,
    srels: &HashMap<String, (String, String)>,
    size: (u64, u64),
) -> Option<VideoInfo> {
    let pic = sd.descendants().find(|n| {
        has_tag(n, "pic")
            && n.descendants().any(|d| {
                has_tag(&d, "videoFile") || has_tag(&d, "audioFile") || has_tag(&d, "media")
            })
    })?;
    let audio_only = pic.descendants().any(|d| has_tag(&d, "audioFile"))
        && !pic.descendants().any(|d| has_tag(&d, "videoFile"));
    // Prefer the embedded file (p14:media r:embed), else the a:videoFile link.
    let rel = |tag: &str, attr: &str| {
        pic.descendants()
            .filter(|d| has_tag(d, tag))
            .find_map(|d| attr_ns(&d, attr))
            .and_then(|id| srels.get(id))
            .map(|(_, t)| t.clone())
    };
    let target = rel("media", "embed")
        .or_else(|| rel("videoFile", "link"))
        .or_else(|| rel("audioFile", "link"))?;
    let source = if target.contains("://") || target.starts_with('/') || target.contains(':') {
        MediaSource::Linked(link_path(&target))
    } else if target.starts_with("ppt/") {
        MediaSource::Embedded(target)
    } else {
        MediaSource::Linked(unescape(&target))
    };
    let c_nv = pic.descendants().find(|d| has_tag(d, "cNvPr"));
    let id = c_nv.and_then(|n| n.attribute("id")).unwrap_or("");
    let name = c_nv
        .and_then(|n| n.attribute("name"))
        .unwrap_or(if audio_only { "Audio" } else { "Video" })
        .to_string();
    let xfrm = pic.descendants().find(|d| has_tag(d, "xfrm"));
    let num = |tag: &str, a: &str| {
        xfrm.and_then(|x| x.children().find(|c| has_tag(c, tag)))
            .and_then(|c| c.attribute(a))
            .and_then(|v| v.parse::<f64>().ok())
    };
    let (sw, sh) = (size.0.max(1) as f64, size.1.max(1) as f64);
    let rect = match (
        num("off", "x"),
        num("off", "y"),
        num("ext", "cx"),
        num("ext", "cy"),
    ) {
        (Some(x), Some(y), Some(w), Some(h)) => [
            (x / sw) as f32,
            (y / sh) as f32,
            (w / sw) as f32,
            (h / sh) as f32,
        ],
        _ => [0.0, 0.0, 1.0, 1.0],
    };
    // Timing: the media call that plays this shape, and its media node.
    let targets_pic = |n: &roxmltree::Node| {
        n.descendants()
            .any(|d| has_tag(&d, "spTgt") && d.attribute("spid") == Some(id))
    };
    let call = sd.descendants().find(|n| {
        has_tag(n, "cTn") && n.attribute("presetClass") == Some("mediacall") && targets_pic(n)
    });
    let auto = call
        .and_then(|c| c.attribute("nodeType"))
        .is_some_and(|t| t == "afterEffect" || t == "withEffect");
    let node = sd
        .descendants()
        .find(|n| has_tag(n, "cMediaNode") && targets_pic(n));
    let volume = node
        .and_then(|n| n.attribute("vol"))
        .and_then(|v| v.parse::<f32>().ok())
        .map_or(1.0, |v| (v / 100_000.0).clamp(0.0, 1.0));
    let looped = node
        .and_then(|n| n.children().find(|c| has_tag(c, "cTn")))
        .and_then(|c| c.attribute("repeatCount"))
        == Some("indefinite");
    Some(VideoInfo {
        source,
        name,
        rect,
        auto,
        looped,
        volume,
        audio_only,
    })
}

/// Copy an embedded file out of the presentation.
pub fn extract(pptx: &Path, part: &str, to: &Path) -> Result<(), String> {
    let file = std::fs::File::open(pptx).map_err(|e| format!("{}: {e}", pptx.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut f = zip.by_name(part).map_err(|e| format!("{part}: {e}"))?;
    let tmp = to.with_extension("part");
    let mut out = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::io::copy(&mut f, &mut out).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, to).map_err(|e| e.to_string())
}

pub fn read(path: &Path) -> Result<Info, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut zip =
        Zip(zip::ZipArchive::new(file).map_err(|_| "Not a PowerPoint file (.pptx)".to_string())?);
    let pres = "ppt/presentation.xml";
    let xml = zip
        .text(pres)
        .ok_or("Not a PowerPoint file (ppt/presentation.xml is missing)")?;
    let doc = roxmltree::Document::parse(&xml).map_err(|e| format!("presentation.xml: {e}"))?;
    let size = slide_size(&doc);
    let pres_rels = rels(&mut zip, pres);
    let ids: Vec<String> = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "sldId")
        .filter_map(|n| {
            // r:id (the relationship), not the plain numeric id.
            n.attributes()
                .find(|a| a.name() == "id" && a.namespace().is_some())
                .map(|a| a.value().to_string())
        })
        .collect();
    let mut slides = Vec::new();
    for (i, rid) in ids.iter().enumerate() {
        let Some((_, part)) = pres_rels.get(rid) else {
            continue;
        };
        let part = part.clone();
        let Some(sx) = zip.text(&part) else { continue };
        let Ok(sd) = roxmltree::Document::parse(&sx) else {
            continue;
        };
        let hidden = sd
            .root_element()
            .attribute("show")
            .is_some_and(|v| matches!(v, "0" | "false"));
        let mut title = placeholder_text(&sd, &["title", "ctrTitle"]);
        if title.is_empty() {
            // No title placeholder: the first text on the slide.
            title = sd
                .descendants()
                .filter(|n| n.tag_name().name() == "p")
                .map(|p| {
                    p.descendants()
                        .filter(|n| n.tag_name().name() == "t")
                        .filter_map(|n| n.text())
                        .collect::<String>()
                })
                .find(|t| !t.trim().is_empty())
                .unwrap_or_default()
                .trim()
                .to_string();
        }
        let srels = rels(&mut zip, &part);
        let notes = srels
            .values()
            .find(|(ty, _)| ty.ends_with("/notesSlide"))
            .and_then(|(_, t)| zip.text(t))
            .and_then(|x| {
                roxmltree::Document::parse(&x)
                    .ok()
                    .map(|d| placeholder_text(&d, &["body"]))
            })
            .unwrap_or_default();
        slides.push(SlideInfo {
            part: 0,
            number: i + 1,
            text: words(&sd),
            advance: advance(&sd),
            title: title.lines().next().unwrap_or_default().to_string(),
            notes,
            hidden,
            transition: transition(&sd),
            video: video(&sd, &srels, size),
            builds: if hidden {
                Vec::new()
            } else {
                crate::builds::parse(&sd)
                    .clicks
                    .iter()
                    .map(|c| Build {
                        fade: c.fade,
                        auto: c.auto,
                        plan: None,
                    })
                    .collect()
            },
            morph: None,
        });
    }
    if slides.is_empty() {
        return Err("The presentation has no slides.".into());
    }
    Ok(Info {
        size,
        slides,
        extra: 0,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn resolves_relative_targets() {
        assert_eq!(
            resolve("ppt/presentation.xml", "slides/slide1.xml"),
            "ppt/slides/slide1.xml"
        );
        assert_eq!(
            resolve("ppt/slides/slide1.xml", "../notesSlides/notesSlide1.xml"),
            "ppt/notesSlides/notesSlide1.xml"
        );
        assert_eq!(
            rels_of("ppt/slides/slide1.xml"),
            "ppt/slides/_rels/slide1.xml.rels"
        );
    }

    /// A presentation saved by a broken program or cut off in a copy is
    /// refused or read as far as it goes, never a crash.
    #[test]
    fn damaged_presentations_never_panic() {
        use std::io::{Read, Write};
        let dir = std::env::temp_dir().join(format!("lantern-damaged-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut rng = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        for name in ["demo.pptx", "video.pptx"] {
            let src = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("testdata")
                .join(name);
            let bytes = std::fs::read(&src).unwrap();
            let mut z = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
            let mut parts = Vec::new();
            for i in 0..z.len() {
                let mut f = z.by_index(i).unwrap();
                let mut data = Vec::new();
                f.read_to_end(&mut data).unwrap();
                parts.push((f.name().to_string(), data));
            }
            let texts: Vec<usize> = (0..parts.len())
                .filter(|i| parts[*i].0.ends_with(".xml") || parts[*i].0.ends_with(".rels"))
                .collect();
            for round in 0..150 {
                let mut parts = parts.clone();
                for _ in 0..1 + next() % 3 {
                    let i = texts[(next() % texts.len() as u64) as usize];
                    let data = &mut parts[i].1;
                    if data.is_empty() {
                        continue;
                    }
                    let at = (next() % data.len() as u64) as usize;
                    match next() % 4 {
                        0 => data.truncate(at),
                        1 => {
                            let end = (at + 1 + (next() % 200) as usize).min(data.len());
                            data.drain(at..end);
                        }
                        2 => data[at] = b"\"<>/=0x9 "[(next() % 9) as usize],
                        _ => {
                            data.splice(at..at, b"\"9999999999999999999\"".iter().copied());
                        }
                    }
                }
                if next() % 5 == 0 {
                    let drop = (next() % parts.len() as u64) as usize;
                    parts.remove(drop);
                }
                let file = dir.join(format!("{round}-{name}"));
                let mut w = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
                let opts = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored);
                for (n, data) in &parts {
                    w.start_file(n.as_str(), opts).unwrap();
                    w.write_all(data).unwrap();
                }
                w.finish().unwrap();
                let _ = read(&file);
                let _ = std::fs::remove_file(&file);
            }
            let cut = dir.join(format!("cut-{name}"));
            for len in (0..bytes.len()).step_by((bytes.len() / 50).max(1)) {
                std::fs::write(&cut, &bytes[..len]).unwrap();
                let _ = read(&cut);
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A copy of a test presentation with one part changed.
    fn changed(name: &str, part: &str, change: impl Fn(String) -> String) -> std::path::PathBuf {
        use std::io::{Read, Write};
        let src = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata")
            .join(name);
        let mut z = zip::ZipArchive::new(std::fs::File::open(src).unwrap()).unwrap();
        let file = std::env::temp_dir().join(format!(
            "lantern-changed-{}-{:?}-{name}",
            std::process::id(),
            std::thread::current().id()
        ));
        let mut w = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
        for i in 0..z.len() {
            let mut f = z.by_index(i).unwrap();
            let mut data = Vec::new();
            f.read_to_end(&mut data).unwrap();
            if f.name() == part {
                data = change(String::from_utf8(data).unwrap()).into_bytes();
            }
            w.start_file(f.name(), zip::write::SimpleFileOptions::default())
                .unwrap();
            w.write_all(&data).unwrap();
        }
        w.finish().unwrap();
        file
    }

    #[test]
    fn hidden_slides_in_both_spellings() {
        for v in ["0", "false"] {
            let f = changed("demo.pptx", "ppt/slides/slide2.xml", |x| {
                x.replacen("<p:sld ", &format!("<p:sld show=\"{v}\" "), 1)
            });
            let info = read(&f).unwrap();
            assert!(info.slides[1].hidden, "show={v}");
            assert_eq!(info.visible().len(), 2, "show={v}");
            let _ = std::fs::remove_file(f);
        }
    }

    #[test]
    fn linked_files_are_found_by_their_address() {
        for (link, path) in [
            (
                "file:///Users/me/My%20Clips/a%C3%A9.mp4",
                "/Users/me/My Clips/aé.mp4",
            ),
            ("file:///C:/Shows/a%20b.mp4", "C:/Shows/a b.mp4"),
            ("my%20clip.mp4", "my clip.mp4"),
            ("100%.mp4", "100%.mp4"),
        ] {
            let mut srels = HashMap::new();
            srels.insert("r1".to_string(), ("video".to_string(), link.to_string()));
            let xml = r#"<p:sld xmlns:a="a" xmlns:p="p" xmlns:r="r"><p:pic><p:nvPr><a:videoFile r:link="r1"/></p:nvPr></p:pic></p:sld>"#;
            let doc = roxmltree::Document::parse(xml).unwrap();
            let v = video(&doc, &srels, (100, 100)).unwrap();
            assert_eq!(v.source, MediaSource::Linked(path.into()), "{link}");
        }
    }

    #[test]
    fn reads_the_demo_presentation() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/demo.pptx");
        let info = read(&p).unwrap();
        assert_eq!(info.slides.len(), 3);
        assert!(
            info.slides[0].notes.contains("Folie 1"),
            "{:?}",
            info.slides[0]
        );
        assert_eq!(info.size, (12_191_695, 6_858_000));
    }

    #[test]
    fn reads_the_video_on_a_slide() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/video.pptx");
        let info = read(&p).unwrap();
        assert!(info.slides[0].video.is_none());
        let v = info.slides[1].video.clone().unwrap();
        assert_eq!(
            v.source,
            MediaSource::Embedded("ppt/media/media1.mp4".into())
        );
        assert!(v.auto, "starts after the slide (afterEffect)");
        assert!(!v.looped);
        assert!((v.volume - 0.8).abs() < 1e-6);
        assert!(!v.audio_only);
        assert!((v.rect[0] - 0.5).abs() < 0.01 && (v.rect[2] - 0.425).abs() < 0.01);
        let to = std::env::temp_dir().join(format!("lantern-media-{}.mp4", std::process::id()));
        extract(&p, "ppt/media/media1.mp4", &to).unwrap();
        assert!(std::fs::metadata(&to).unwrap().len() > 10_000);
        let _ = std::fs::remove_file(to);
    }

    #[test]
    fn reads_an_audio_clip() {
        let x = r#"<p:sld xmlns:p="p" xmlns:a="a" xmlns:r="r" xmlns:p14="q"><p:cSld><p:spTree>
<p:pic><p:nvPicPr><p:cNvPr id="4" name="song.mp3"/><p:nvPr><a:audioFile r:link="rId2"/>
<p:extLst><p:ext><p14:media r:embed="rId3"/></p:ext></p:extLst></p:nvPr></p:nvPicPr>
<p:spPr><a:xfrm><a:off x="100" y="100"/><a:ext cx="50" cy="50"/></a:xfrm></p:spPr></p:pic>
</p:spTree></p:cSld></p:sld>"#;
        let doc = roxmltree::Document::parse(x).unwrap();
        let mut rels = HashMap::new();
        rels.insert(
            "rId3".to_string(),
            ("media".to_string(), "ppt/media/media1.mp3".to_string()),
        );
        let v = video(&doc, &rels, (1000, 500)).unwrap();
        assert!(v.audio_only);
        assert_eq!(v.name, "song.mp3");
        assert_eq!(
            v.source,
            MediaSource::Embedded("ppt/media/media1.mp3".into())
        );
        assert!(!v.auto, "plays on click");
    }

    #[test]
    fn transitions() {
        let t = |x: &str| transition(&roxmltree::Document::parse(x).unwrap());
        let x = r#"<p:sld xmlns:p="p"><p:transition spd="slow"><p:fade/></p:transition></p:sld>"#;
        assert_eq!(t(x), Transition::Fade(1.0));
        let x = r#"<p:sld xmlns:p="p" xmlns:p14="q"><p:transition p14:dur="300"><p:push/></p:transition></p:sld>"#;
        assert_eq!(t(x), Transition::Effect(Fx::Push(Dir::Left), 0.3));
        let x = r#"<p:sld xmlns:p="p"><p:transition/></p:sld>"#;
        assert_eq!(t(x), Transition::Cut);
        let x = r#"<p:sld xmlns:p="p"/>"#;
        assert_eq!(t(x), Transition::Cut);
    }
}
