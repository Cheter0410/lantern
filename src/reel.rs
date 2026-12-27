//! All presentations of the show as one long deck: their pages follow each other, and each
//! presentation keeps a thread of its own for drawing.

use crate::deck::{Deck, Kind, Rendered};
use std::sync::Arc;

struct Part {
    /// None: the file can't be opened, its pages are black.
    deck: Option<Arc<Deck>>,
    /// Its first page.
    from: usize,
    pages: usize,
}

#[derive(Default)]
pub struct Reel {
    parts: Vec<Part>,
    pub pages: usize,
}

impl Reel {
    /// Add a presentation with `pages` pages; returns its first page.
    pub fn push(&mut self, deck: Option<Arc<Deck>>, pages: usize) -> usize {
        let from = self.pages;
        self.pages += pages;
        self.parts.push(Part { deck, from, pages });
        from
    }

    fn part_of(&self, page: usize) -> Option<&Part> {
        self.parts
            .iter()
            .find(|p| page >= p.from && page < p.from + p.pages)
    }

    /// Whether there is anything to draw on this page.
    pub fn draws(&self, page: usize) -> bool {
        self.part_of(page).is_some_and(|p| p.deck.is_some())
    }

    /// Width / height of a presentation's pages.
    pub fn aspect(&self, part: usize) -> f32 {
        self.parts
            .get(part)
            .and_then(|p| p.deck.as_ref())
            .or_else(|| self.parts.iter().find_map(|p| p.deck.as_ref()))
            .map_or(16.0 / 9.0, |d| d.aspect)
    }

    /// The pictures needed now, the most urgent first (replaces what was asked for before).
    pub fn want(&self, jobs: &[(usize, u32, u32, Kind)]) {
        for p in &self.parts {
            let Some(d) = &p.deck else { continue };
            let own: Vec<_> = jobs
                .iter()
                .filter(|(n, ..)| *n >= p.from && *n < p.from + p.pages)
                .map(|(n, w, h, k)| (n - p.from, *w, *h, *k))
                .collect();
            d.want(&own);
        }
    }

    pub fn thumb(&self, page: usize, w: u32, h: u32) {
        if let Some(p) = self.part_of(page) {
            if let Some(d) = &p.deck {
                d.thumb(page - p.from, w, h);
            }
        }
    }

    pub fn poll(&self) -> Vec<Rendered> {
        let mut out = Vec::new();
        for p in &self.parts {
            let done = p.deck.as_ref().map(|d| d.poll()).unwrap_or_default();
            out.extend(done.into_iter().map(|mut r| {
                r.page += p.from;
                r
            }));
        }
        out
    }
}
