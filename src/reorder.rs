//! Slides in another order, written into the presentation itself (.pptx and .odp). Only the
//! list of slides changes; everything else is copied as it is. The file from before is kept in
//! `Backups` next to it.

use std::io::{Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Whether the order can be written into this file.
pub fn can_write(file: &Path) -> bool {
    kind(file).is_some()
}

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Pptx,
    Odp,
}

fn kind(file: &Path) -> Option<Format> {
    let e = file.extension()?.to_str()?.to_ascii_lowercase();
    match e.as_str() {
        "pptx" => Some(Format::Pptx),
        "odp" => Some(Format::Odp),
        _ => None,
    }
}

/// Why the file must not be written now (another program has it open, it is locked).
pub fn busy(file: &Path) -> Option<String> {
    let name = file.file_name()?.to_string_lossy().to_string();
    let beside = |n: &str| file.with_file_name(n).exists();
    let (a, b) = (format!("~${name}"), format!(".~lock.{name}#"));
    let (program, lock) = if beside(&a) {
        ("PowerPoint", a)
    } else if beside(&b) {
        ("LibreOffice", b)
    } else {
        let read_only = std::fs::metadata(file).is_ok_and(|m| m.permissions().readonly());
        return read_only
            .then(|| format!("{name} is write-protected, the order can't be changed."));
    };
    Some(format!(
        "{name} is open in {program}. Close it there first, then move the slide. (Not open there? \
         Then a lock file was left next to it: {lock}.)"
    ))
}

/// Write the slides in a new order. `numbers`: the slides that are not hidden, by their number in
/// the file (from 1), in the order wanted. Hidden slides keep their places.
/// `backup`: keep the file from before.
pub fn write(file: &Path, numbers: &[usize], backup: bool) -> Result<(), String> {
    let format = kind(file).ok_or("The order can't be written into this kind of file.")?;
    if let Some(b) = busy(file) {
        return Err(b);
    }
    let part = match format {
        Format::Pptx => "ppt/presentation.xml",
        Format::Odp => "content.xml",
    };
    let at = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
    let source = std::fs::File::open(file).map_err(|e| at(&e))?;
    let mut zip = zip::ZipArchive::new(source).map_err(|e| at(&e))?;
    let mut xml = String::new();
    zip.by_name(part)
        .map_err(|e| at(&e))?
        .read_to_string(&mut xml)
        .map_err(|e| at(&e))?;
    let new = match format {
        Format::Pptx => pptx_order(&xml, numbers)?,
        Format::Odp => odp_order(&xml, numbers)?,
    };
    if new == xml {
        return Ok(());
    }
    // The new file next to the old one, complete before it takes its place.
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let tmp = file.with_file_name(format!(".{name}.lantern-{}", std::process::id()));
    let done = (|| -> Result<(), String> {
        let out = std::fs::File::create(&tmp).map_err(|e| at(&e))?;
        let mut w = zip::ZipWriter::new(out);
        for i in 0..zip.len() {
            let f = zip.by_index_raw(i).map_err(|e| at(&e))?;
            if f.name() == part {
                drop(f);
                let o = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated);
                w.start_file(part, o).map_err(|e| at(&e))?;
                w.write_all(new.as_bytes()).map_err(|e| at(&e))?;
            } else {
                w.raw_copy_file(f).map_err(|e| at(&e))?;
            }
        }
        let f = w.finish().map_err(|e| at(&e))?;
        f.sync_all().map_err(|e| at(&e))?;
        check(&tmp, format, part, &new)?;
        if let Ok(m) = std::fs::metadata(file) {
            let _ = std::fs::set_permissions(&tmp, m.permissions());
        }
        if backup {
            keep(file)?;
        }
        std::fs::rename(&tmp, file).map_err(|e| at(&e))
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// The new file can be read and has the new order.
fn check(file: &Path, format: Format, part: &str, new: &str) -> Result<(), String> {
    let bad = || "The new file could not be read back; nothing was changed.".to_string();
    if format == Format::Pptx {
        crate::pptx::read(file).map_err(|_| bad())?;
    }
    let f = std::fs::File::open(file).map_err(|_| bad())?;
    let mut zip = zip::ZipArchive::new(f).map_err(|_| bad())?;
    let mut back = String::new();
    zip.by_name(part)
        .map_err(|_| bad())?
        .read_to_string(&mut back)
        .map_err(|_| bad())?;
    if back == new {
        Ok(())
    } else {
        Err(bad())
    }
}

/// A copy in `Backups` next to the file.
fn keep(file: &Path) -> Result<PathBuf, String> {
    let dir = file.parent().unwrap_or(Path::new(".")).join("Backups");
    let bad = |e: std::io::Error| format!("No backup could be made, nothing was changed: {e}");
    std::fs::create_dir_all(&dir).map_err(bad)?;
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let ext = file.extension().unwrap_or_default().to_string_lossy();
    let when = chrono::Local::now().format("%Y-%m-%d %H-%M-%S");
    let mut to = dir.join(format!("{stem} {when}.{ext}"));
    let mut n = 2;
    while to.exists() {
        to = dir.join(format!("{stem} {when} ({n}).{ext}"));
        n += 1;
    }
    std::fs::copy(file, &to).map_err(bad)?;
    Ok(to)
}

const OTHER: &str = "The presentation has other slides than here. Reload it first.";

/// What comes at each place: hidden slides stay, the others follow `numbers`.
fn places(count: usize, hidden: &[bool], numbers: &[usize]) -> Result<Vec<usize>, String> {
    let mut wanted = numbers.to_vec();
    wanted.sort_unstable();
    let shown = (0..count).filter(|i| !hidden.get(*i).copied().unwrap_or(false));
    if !shown.map(|i| i + 1).eq(wanted.iter().copied()) {
        return Err(OTHER.into());
    }
    let mut next = numbers.iter();
    (0..count)
        .map(|i| {
            if hidden.get(i).copied().unwrap_or(false) {
                Ok(i)
            } else {
                next.next().map(|n| n - 1).ok_or_else(|| OTHER.to_string())
            }
        })
        .collect()
}

/// `text` with the pieces at `at` in another order.
fn reordered(text: &str, at: &[Range<usize>], order: &[usize]) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (place, what) in at.iter().zip(order) {
        out.push_str(text.get(from..place.start)?);
        out.push_str(text.get(at.get(*what)?.clone())?);
        from = place.end;
    }
    out.push_str(text.get(from..)?);
    Some(out)
}

fn pptx_order(xml: &str, numbers: &[usize]) -> Result<String, String> {
    let bad = |e: roxmltree::Error| format!("presentation.xml: {e}");
    let doc = roxmltree::Document::parse(xml).map_err(bad)?;
    let list = doc
        .root_element()
        .children()
        .find(|n| n.tag_name().name() == "sldIdLst")
        .ok_or(OTHER)?;
    let slides: Vec<_> = list
        .children()
        .filter(|n| n.tag_name().name() == "sldId")
        .collect();
    // Hidden ones are not among `numbers`.
    let hidden: Vec<bool> = (1..=slides.len()).map(|n| !numbers.contains(&n)).collect();
    let order = places(slides.len(), &hidden, numbers)?;
    let ranges: Vec<_> = slides.iter().map(|n| n.range()).collect();
    let plain = |n: &roxmltree::Node| {
        n.attributes()
            .find(|a| a.name() == "id" && a.namespace().is_none())
            .map(|a| a.value().to_string())
    };
    let ids: Vec<String> = slides.iter().filter_map(plain).collect();
    let new_ids: Vec<&String> = order.iter().filter_map(|i| ids.get(*i)).collect();
    let mut out = reordered(xml, &ranges, &order).ok_or(OTHER)?;
    // The sections name their slides again.
    let sections: Vec<_> = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "section")
        .filter_map(|s| s.children().find(|n| n.tag_name().name() == "sldIdLst"))
        .collect();
    if !sections.is_empty() {
        let of = |id: &str| {
            sections.iter().position(|s| {
                s.children()
                    .any(|c| c.is_element() && plain(&c).as_deref() == Some(id))
            })
        };
        let was: Vec<Option<usize>> = new_ids.iter().map(|id| of(id)).collect();
        let now = in_sections(&was);
        // From the back, so that the places before stay right. (They are after the slide
        // list, whose length has not changed.)
        for (n, s) in sections.iter().enumerate().rev() {
            let text = xml.get(s.range()).unwrap_or_default();
            let tag: String = text
                .chars()
                .skip(1)
                .take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/')
                .collect();
            let prefix = tag.rsplit_once(':').map(|p| format!("{}:", p.0));
            let prefix = prefix.unwrap_or_default();
            let own: String = new_ids
                .iter()
                .zip(&now)
                .filter(|(_, s)| **s == n)
                .map(|(id, _)| format!("<{prefix}sldId id=\"{id}\"/>"))
                .collect();
            if s.range().start < list.range().end {
                return Err("This presentation is set up in a way Lantern can't write.".into());
            }
            out.replace_range(s.range(), &format!("<{tag}>{own}</{tag}>"));
        }
    }
    roxmltree::Document::parse(&out).map_err(bad)?;
    Ok(out)
}

/// The section of each slide after a move. Sections follow each other: as many slides as
/// possible keep theirs, the moved ones join those before them.
fn in_sections(was: &[Option<usize>]) -> Vec<usize> {
    let n = was.len();
    // Longest run of slides whose sections never go back.
    let mut best: Vec<(usize, Option<usize>)> = vec![(0, None); n];
    let mut end = None;
    for i in 0..n {
        let Some(s) = was[i] else { continue };
        best[i] = (1, None);
        for j in 0..i {
            if was[j].is_some_and(|t| t <= s) && best[j].0 + 1 > best[i].0 {
                best[i] = (best[j].0 + 1, Some(j));
            }
        }
        if end.is_none_or(|e: usize| best[i].0 > best[e].0) {
            end = Some(i);
        }
    }
    let mut keeps = vec![false; n];
    while let Some(i) = end {
        keeps[i] = true;
        end = best[i].1;
    }
    let first = (0..n).find(|i| keeps[*i]).and_then(|i| was[i]);
    let mut now = first.unwrap_or(0);
    (0..n)
        .map(|i| {
            if let Some(s) = was[i].filter(|_| keeps[i]) {
                now = s;
            }
            now
        })
        .collect()
}

fn odp_order(xml: &str, numbers: &[usize]) -> Result<String, String> {
    let bad = |e: roxmltree::Error| format!("content.xml: {e}");
    let doc = roxmltree::Document::parse(xml).map_err(bad)?;
    let pages: Vec<_> = doc
        .descendants()
        .find(|n| n.tag_name().name() == "presentation" && n.children().any(|c| c.is_element()))
        .map(|p| {
            p.children()
                .filter(|c| c.tag_name().name() == "page")
                .collect()
        })
        .unwrap_or_default();
    if pages.len() != numbers.len() {
        return Err("Hidden slides in this file: change the order in LibreOffice.".into());
    }
    let order = places(pages.len(), &[], numbers)?;
    let ranges: Vec<_> = pages.iter().map(|n| n.range()).collect();
    let out = reordered(xml, &ranges, &order).ok_or(OTHER)?;
    roxmltree::Document::parse(&out).map_err(bad)?;
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const PRES: &str = r#"<p:presentation xmlns:p="p" xmlns:r="r"><p:sldIdLst><p:sldId id="256" r:id="rId1"/><p:sldId id="257" r:id="rId2"/><p:sldId id="258" r:id="rId3"/><p:sldId id="259" r:id="rId4"/></p:sldIdLst><p:sldSz cx="1" cy="1"/><p:extLst><p:ext uri="x"><p14:sectionLst xmlns:p14="s"><p14:section name="A" id="{1}"><p14:sldIdLst><p14:sldId id="256"/><p14:sldId id="257"/></p14:sldIdLst></p14:section><p14:section name="B" id="{2}"><p14:sldIdLst><p14:sldId id="258"/><p14:sldId id="259"/></p14:sldIdLst></p14:section></p14:sectionLst></p:ext></p:extLst></p:presentation>"#;

    fn ids(xml: &str, list: usize) -> Vec<String> {
        let doc = roxmltree::Document::parse(xml).unwrap();
        let lists: Vec<_> = doc
            .descendants()
            .filter(|n| n.tag_name().name() == "sldIdLst")
            .collect();
        lists[list]
            .children()
            .filter_map(|c| c.attribute("id").map(str::to_string))
            .collect()
    }

    #[test]
    fn a_moved_slide_takes_its_section_along() {
        // The first slide goes to the end: into the section there.
        let out = pptx_order(PRES, &[2, 3, 4, 1]).unwrap();
        assert_eq!(ids(&out, 0), ["257", "258", "259", "256"]);
        assert_eq!(ids(&out, 1), ["257"]);
        assert_eq!(ids(&out, 2), ["258", "259", "256"]);
        assert!(out.contains(r#"<p:sldId id="256" r:id="rId1"/></p:sldIdLst>"#));
    }

    #[test]
    fn hidden_slides_keep_their_place() {
        // Slide 2 is hidden.
        let out = pptx_order(PRES, &[4, 1, 3]).unwrap();
        assert_eq!(ids(&out, 0), ["259", "257", "256", "258"]);
        assert!(pptx_order(PRES, &[1, 2, 3, 5]).is_err(), "not this file");
        assert_eq!(
            pptx_order(PRES, &[1, 2, 3, 4]).map(|x| ids(&x, 0)),
            Ok(ids(PRES, 0))
        );
    }

    #[test]
    fn writes_the_file_and_keeps_the_old_one() {
        let d = std::env::temp_dir().join(format!("lantern-reorder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("talk.pptx");
        std::fs::copy("testdata/motion.pptx", &f).unwrap();
        let before = crate::pptx::read(&f).unwrap();
        let mut order: Vec<usize> = before.visible().iter().map(|s| s.number).collect();
        order.rotate_left(1);
        std::fs::write(d.join("~$talk.pptx"), b"x").unwrap();
        assert!(write(&f, &order, true).unwrap_err().contains("PowerPoint"));
        std::fs::remove_file(d.join("~$talk.pptx")).unwrap();
        write(&f, &order, true).unwrap();
        let after = crate::pptx::read(&f).unwrap();
        let titles = |i: &crate::pptx::Info| -> Vec<String> {
            i.visible().iter().map(|s| s.text.clone()).collect()
        };
        let mut wanted = titles(&before);
        wanted.rotate_left(1);
        assert_eq!(titles(&after), wanted);
        let kept: Vec<_> = std::fs::read_dir(d.join("Backups"))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(
            titles(&crate::pptx::read(&kept[0].path()).unwrap()),
            titles(&before)
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn odp_pages_change_places() {
        let x = r#"<o:c xmlns:o="o" xmlns:d="d"><o:presentation><d:page n="1"/><d:page n="2"><d:x/></d:page><s/></o:presentation></o:c>"#;
        let out = odp_order(x, &[2, 1]).unwrap();
        assert!(out.contains(r#"<d:page n="2"><d:x/></d:page><d:page n="1"/><s/>"#));
    }
}
