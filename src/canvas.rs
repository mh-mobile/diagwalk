//! Lays the diagram out again on a grid of character cells.

use crate::svg::{Anchor, Change, Diagram, Edge, Owner, Text};
use crate::text::{trim, wide, width, wrap};
use std::collections::HashMap;

/// The character in a cell. The right half of a full-width character is Tail.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ink {
    Ch(char),
    Tail,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part {
    Frame,
    Life,
    Note,
    Border,
    Fill,
    Bar,
    Name,
    /// What a pull request did to the box: [+], [~] or [−]
    Mark,
    Wire,
    Head,
}

#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub ink: Ink,
    pub owner: Owner,
    pub part: Part,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// The length of one column and one row when keeping the aspect ratio (a row is as tall as 2 columns).
pub fn square(per: f64) -> (f64, f64) {
    (per, 2.0 * per)
}

/// The most cells the area and its boxes are drawn with. More takes long and much memory
/// (`--print 1000` of a diagram 201 wide and 100000 tall took over 30 s and 1.5 GB).
const CELLS: f64 = 2e6;

/// per, made coarser (in the same ratio) when the area and its boxes, as far as they can reach (see col),
/// would take more than CELLS cells.
fn step(d: &Diagram, per: (f64, f64)) -> (f64, f64) {
    let [x0, y0, w, h] = d.area;
    let (mut l, mut t, mut r, mut b) = (x0, y0, x0 + w, y0 + h);
    for &[x, y, nw, nh] in d.nodes.iter().map(|n| &n.rect) {
        (l, t, r, b) = (l.min(x), t.min(y), r.max(x + nw), b.max(y + nh));
    }
    let cells = (r.min(x0 + 2.0 * w) - l.max(x0 - w)) / per.0 * ((b.min(y0 + 2.0 * h) - t.max(y0 - h)) / per.1);
    let k = (cells / CELLS).sqrt().max(1.0);
    (per.0 * k, per.1 * k)
}

pub struct Canvas {
    /// The length per column and per row asked for (View::canvas redraws when it changes). The aspect ratio isn't kept
    pub per: (f64, f64),
    /// What it is drawn with: per, or coarser when that would take too many cells.
    /// ponytail: the screen keeps its place by the ratio of per, so zooming in past this on a huge diagram may move
    /// the view; make per the drawn size there if such diagrams become real
    step: (f64, f64),
    area: [f64; 4],
    cells: HashMap<(i32, i32), Cell>,
    /// For each line, the cells from its start to its end
    pub tracks: Vec<Vec<(i32, i32)>>,
    /// Where each box is
    pub spans: Vec<Span>,
    /// The area where something is drawn
    pub bounds: Span,
}

impl Canvas {
    pub fn new(d: &Diagram, per: (f64, f64)) -> Canvas {
        // A size that isn't a positive number (`--print NaN`) would pile everything on one cell
        let fine = |n: f64| n.is_finite() && n > 0.0;
        let per = if fine(per.0) && fine(per.1) { per } else { square(Canvas::readable(d)) };
        let mut c = Canvas {
            per,
            step: step(d, per),
            area: d.area,
            cells: HashMap::new(),
            tracks: vec![],
            spans: vec![],
            bounds: Span { left: 0, top: 0, right: 0, bottom: 0 },
        };
        c.paint(d);
        let keys = || c.cells.keys();
        c.bounds = Span {
            left: keys().map(|k| k.1).min().unwrap_or(0),
            top: keys().map(|k| k.0).min().unwrap_or(0),
            right: keys().map(|k| k.1).max().unwrap_or(0),
            bottom: keys().map(|k| k.0).max().unwrap_or(0),
        };
        c
    }

    pub fn get(&self, r: i32, c: i32) -> Option<&Cell> {
        self.cells.get(&(r, c))
    }

    /// Places far outside the diagram (x="1e9") are kept within one area of it, or drawing would take minutes.
    pub fn col(&self, x: f64) -> i32 {
        let [x0, _, w, _] = self.area;
        ((x.max(x0 - w).min(x0 + 2.0 * w) - x0) / self.step.0).round() as i32
    }

    pub fn row(&self, y: f64) -> i32 {
        let [_, y0, _, h] = self.area;
        ((y.max(y0 - h).min(y0 + 2.0 * h) - y0) / self.step.1).round() as i32
    }

    fn set(&mut self, r: i32, c: i32, ch: char, owner: Owner, part: Part) {
        match self.cells.get(&(r, c)).map(|x| x.ink) {
            // So half of a full-width character is never left on its own
            Some(Ink::Tail) => {
                if let Some(left) = self.cells.get_mut(&(r, c - 1)) {
                    left.ink = Ink::Ch(' ');
                }
            }
            Some(Ink::Ch(old)) if wide(old) == 2 && wide(ch) != 2 => {
                if let Some(right) = self.cells.get_mut(&(r, c + 1)) {
                    right.ink = Ink::Ch(' ');
                }
            }
            _ => {}
        }
        if wide(ch) == 2 {
            if let Some(Cell { ink: Ink::Ch(old), .. }) = self.cells.get(&(r, c + 1)).copied()
                && wide(old) == 2
                    && let Some(after) = self.cells.get_mut(&(r, c + 2)) {
                        after.ink = Ink::Ch(' ');
                    }
            self.cells.insert((r, c + 1), Cell { ink: Ink::Tail, owner, part });
        }
        self.cells.insert((r, c), Cell { ink: Ink::Ch(ch), owner, part });
    }

    fn write(&mut self, r: i32, mut c: i32, s: &str, owner: Owner, part: Part) {
        for ch in s.chars().filter(|&ch| wide(ch) > 0) {
            self.set(r, c, ch, owner, part);
            c += wide(ch) as i32;
        }
    }

    fn span(&self, [x, y, w, h]: [f64; 4]) -> Span {
        let (left, top) = (self.col(x), self.row(y));
        if h < 20.0 && (w > 2.0 * h || w < 20.0) {
            // A bar (waterfall) is one row
            let top = self.row(y + h / 2.0);
            return Span { left, top, right: left.max(self.col(x + w) - 1), bottom: top };
        }
        Span { left, top, right: (left + 4).max(self.col(x + w) - 1), bottom: (top + 2).max(self.row(y + h) - 1) }
    }

    fn frame(&mut self, s: Span, owner: Owner, part: Part, marks: &str) {
        let m: Vec<char> = marks.chars().collect();
        for c in s.left..=s.right {
            self.set(s.top, c, m[0], owner, part);
            self.set(s.bottom, c, m[0], owner, part);
        }
        for r in s.top..=s.bottom {
            self.set(r, s.left, m[1], owner, part);
            self.set(r, s.right, m[1], owner, part);
        }
        for (r, c, ch) in [(s.top, s.left, m[2]), (s.top, s.right, m[3]), (s.bottom, s.left, m[4]), (s.bottom, s.right, m[5])] {
            self.set(r, c, ch, owner, part);
        }
    }

    fn start(&self, t: &Text, w: usize) -> i32 {
        self.col(t.x)
            - match t.anchor {
                Anchor::Start => 0,
                Anchor::Middle => w as i32 / 2,
                Anchor::End => w as i32,
            }
    }

    fn paint(&mut self, d: &Diagram) {
        for f in &d.frames {
            let [x, y, w, h] = *f;
            let s = Span { left: self.col(x), top: self.row(y), right: self.col(x + w) - 1, bottom: self.row(y + h) - 1 };
            self.frame(s, Owner::Back, Part::Frame, "╌╎╭╮╰╯");
        }
        for &[x1, y1, x2, y2] in &d.lines {
            if x1 == x2 {
                for r in self.row(y1.min(y2))..=self.row(y1.max(y2)) {
                    self.set(r, self.col(x1), '┊', Owner::Back, Part::Life);
                }
            } else if y1 == y2 {
                for c in self.col(x1.min(x2))..=self.col(x1.max(x2)) {
                    self.set(self.row(y1), c, '┄', Owner::Back, Part::Life);
                }
            }
        }
        for &[x, y, w, h] in &d.bars {
            for r in self.row(y)..=self.row(y + h) {
                self.set(r, self.col(x + w / 2.0), '┃', Owner::Back, Part::Life);
            }
        }
        let mut notes: Vec<&Text> = d.texts.iter().filter(|t| t.owner == Owner::Back).collect();
        notes.sort_by(|a, b| a.x.total_cmp(&b.x));
        let mut ends: HashMap<i32, i32> = HashMap::new(); // for each row, the column after where writing ended
        self.spans = d.nodes.iter().map(|n| self.span(n.rect)).collect();
        // Bars from different heights that round to one row would run into one ("Look up inventory" vanished
        // from a waterfall at `--print 80`): each goes at least a row below the bar above it
        let mid = |n: usize| d.nodes[n].rect[1] + d.nodes[n].rect[3] / 2.0;
        let mut bars: Vec<usize> = (0..d.nodes.len()).filter(|&n| self.spans[n].top == self.spans[n].bottom).collect();
        bars.sort_by(|&a, &b| mid(a).total_cmp(&mid(b)));
        for i in 1..bars.len() {
            let (above, n) = (bars[i - 1], bars[i]);
            let top = if mid(n) - mid(above) > 1.0 { self.spans[n].top.max(self.spans[above].top + 1) } else { self.spans[above].top };
            (self.spans[n].top, self.spans[n].bottom) = (top, top);
        }
        let boxes = self.spans.clone();
        for t in notes {
            let mut s = trim(&t.s, 60);
            let w = width(&s) as i32;
            let on = |r: i32, c: i32| boxes.iter().filter(move |b| b.top <= r && r <= b.bottom && b.left < c + w && c <= b.right);
            // A name whose head alone is over a box moves to the box's right (hidden by the box drawn later, "loop" became "oop")
            // If where it moves to is over a box again, it doesn't move (the name would be split on both sides of the box)
            let at = |r: i32| {
                let c = self.start(t, w as usize).max(0).max(ends.get(&r).map_or(0, |e| e + 1));
                match on(r, c).find(|b| b.left <= c && c + w > b.right + 1) {
                    Some(b) if on(r, b.right + 1).next().is_none() => b.right + 1,
                    _ => c,
                }
            };
            let mut r = self.row(t.y - t.size / 3.0);
            let mut c = at(r);
            // A box over part of it leaves scraps on both sides ("sg┌──┐00"): use the row above or below,
            // else cut it before the box, else leave it out. One all under a box stays hidden, as before
            let hidden = on(r, c).any(|b| b.left <= c && c + w <= b.right + 1);
            if !hidden && on(r, c).next().is_some() {
                if let Some(free) = [r - 1, r + 1].into_iter().map(|r| (r, at(r))).find(|&(r, c)| on(r, c).next().is_none()) {
                    (r, c) = free;
                } else if let Some(first) = on(r, c).map(|b| b.left).min().filter(|&left| left > c + 1) {
                    s = trim(&s, (first - c - 1) as usize);
                } else {
                    continue;
                }
            }
            self.write(r, c, &s, Owner::Back, Part::Note);
            ends.insert(r, c + width(&s) as i32);
        }
        for n in 0..d.edges.len() {
            self.wire(d, n);
        }
        for n in 0..d.nodes.len() {
            self.node(d, n, self.spans[n]);
        }
        for n in 0..d.edges.len() {
            self.name(d, n);
        }
    }

    fn node(&mut self, d: &Diagram, n: usize, s: Span) {
        let owner = Owner::Node(n);
        let [x, _, w, _] = d.nodes[n].rect;
        let bar = s.top == s.bottom;
        if bar {
            self.write(s.top, s.left, &"█".repeat((s.right - s.left + 1) as usize), owner, Part::Bar);
        }
        let mine = || d.texts.iter().filter(move |t| t.owner == owner);
        let away = |t: &&Text| bar || t.x < x - 2.0 || t.x > x + w + 2.0;
        let mark = d.nodes[n].change.map(Change::mark);
        for t in mine().filter(away) {
            let c = self.start(t, width(&t.s));
            let room = if c < s.left { (s.left - c - 1).max(0) as usize } else { 40 };
            let r = if bar { s.top } else { self.row(t.y - t.size / 3.0) };
            self.write(r, c.max(0), &trim(&t.s, room), owner, Part::Name);
            // A bar has no border to carry its mark: before its name
            if bar && t.label && c >= 2 && let Some(m) = mark {
                self.set(r, c - 2, m, owner, Part::Mark);
            }
        }
        if bar {
            return;
        }
        for r in s.top..=s.bottom {
            self.write(r, s.left, &" ".repeat((s.right - s.left + 1) as usize), owner, Part::Fill);
        }
        self.frame(s, owner, Part::Border, "─│┌┐└┘");
        // On the top border, so it reads without color and takes no row from the names
        if let Some(m) = mark {
            self.write(s.top, s.left + 1, &format!("[{m}]"), owner, Part::Mark);
        }
        // Text at close heights goes on one row
        let mut inside: Vec<&Text> = mine().filter(|t| !away(t)).collect();
        inside.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
        let mut rows: Vec<Vec<&Text>> = vec![];
        for t in inside {
            match rows.last_mut() {
                Some(row) if (row[0].y - t.y).abs() <= 1.0 => row.push(t),
                _ => rows.push(vec![t]),
            }
        }
        let high = (s.bottom - s.top - 1).max(0) as usize;
        if rows.len() > high {
            // If they don't all fit, names first
            rows.sort_by_key(|row| !row.iter().any(|t| t.label));
            rows.truncate(high);
            rows.sort_by(|a, b| a[0].y.total_cmp(&b[0].y));
            // Say so at the end of the bottom border (a name's second line and class members just vanished)
            self.set(s.bottom, s.right - 1, '…', owner, Part::Border);
        }
        // With rows to spare, long words are wrapped
        let room = (s.right - s.left - 1).max(0) as usize;
        let mut spare = high - rows.len();
        let mut split: Vec<Vec<Text>> = vec![];
        for row in rows {
            let mut parts = vec![];
            if let [t] = row[..] {
                let fit = if t.anchor == Anchor::Middle { room } else { room.saturating_sub(1) };
                if width(&t.s) > fit && fit >= 4 && spare > 0 {
                    let mut lines = wrap(&t.s, fit);
                    if lines.len() > spare + 1 {
                        let rest: String = lines.split_off(spare).join(" ");
                        lines.push(rest);
                    }
                    spare -= lines.len() - 1;
                    parts = lines.into_iter().map(|s| vec![Text { s, ..t.clone() }]).collect();
                }
            }
            if parts.is_empty() {
                parts = vec![row.into_iter().cloned().collect()];
            }
            split.extend(parts);
        }
        let first = s.top + 1 + ((high - split.len()) / 2) as i32;
        for (i, row) in split.iter().enumerate() {
            self.line(first + i as i32, s.left + 1, s.right - 1, &row.iter().collect::<Vec<_>>(), owner);
        }
    }

    /// One row inside a box. If there are several, at their original positions, without overlapping.
    fn line(&mut self, r: i32, left: i32, right: i32, row: &[&Text], owner: Owner) {
        let room = (right - left + 1).max(0) as usize;
        if let [t] = row {
            let middle = t.anchor == Anchor::Middle;
            let s = trim(&t.s, if middle { room } else { room.saturating_sub(1) });
            let c = if middle { left + (room as i32 - width(&s) as i32) / 2 } else { left + 1 };
            return self.write(r, c, &s, owner, Part::Name);
        }
        let mut row: Vec<&&Text> = row.iter().collect();
        row.sort_by(|a, b| a.x.total_cmp(&b.x));
        // If they don't all fit, the longest give way first, so a short one ("+", "PK", a member's name) stays whole
        // ("-   as… Option<Askin…" cut the name to 2 letters)
        let full: Vec<usize> = row.iter().map(|t| width(&t.s)).collect();
        let mut most = full.iter().copied().max().unwrap_or(0);
        while most > 1 && full.iter().map(|&w| w.min(most)).sum::<usize>() + row.len() - 1 > room {
            most -= 1;
        }
        let w: Vec<i32> = full.iter().map(|&w| w.min(most) as i32).collect();
        // Where they were, moved apart only as far as needed to keep a space between them
        let mut at: Vec<i32> = row.iter().zip(&w).map(|(t, &w)| self.start(t, w as usize)).collect();
        for i in 0..at.len() {
            at[i] = at[i].max(if i == 0 { left } else { at[i - 1] + w[i - 1] + 1 });
        }
        for i in (0..at.len()).rev() {
            at[i] = at[i].min(at.get(i + 1).map_or(right + 1, |next| next - 1) - w[i]);
        }
        for i in 0..at.len() {
            let c = at[i].max(left);
            let end = at.get(i + 1).map_or(right + 1, |next| next - 1);
            self.write(r, c, &trim(&row[i].s, (end - c).clamp(0, w[i]) as usize), owner, Part::Name);
        }
    }

    /// The cells a line turns at. A level line from a box's side runs on the box's inner rows, not along its
    /// top or bottom border ("└──────┘────►└────" looked as if it joined the corners).
    fn route(&self, e: &Edge) -> Vec<(i32, i32)> {
        let mut pts: Vec<(i32, i32)> = e.points.iter().map(|&(x, y)| (self.col(x), self.row(y))).collect();
        let any = (i32::MIN, i32::MAX);
        let inner = |n: usize, (x, y): (i32, i32)| {
            let s = self.spans[n];
            if s.left - 1 <= x && x <= s.right + 1 && s.top <= y && y <= s.bottom { (s.top + 1, s.bottom - 1) } else { any }
        };
        // The first and the last part (the same part when there are two points)
        let last = pts.len().saturating_sub(1);
        for k in [0, last.saturating_sub(1)] {
            if k >= last || pts[k].1 != pts[k + 1].1 {
                continue;
            }
            let (a, b) = (if k == 0 { inner(e.from, pts[0]) } else { any }, if k + 1 == last { inner(e.to, pts[last]) } else { any });
            let (lo, hi) = (a.0.max(b.0), a.1.min(b.1));
            if lo <= hi {
                let y = pts[k].1.clamp(lo, hi);
                (pts[k].1, pts[k + 1].1) = (y, y);
            }
        }
        pts
    }

    fn wire(&mut self, d: &Diagram, n: usize) {
        let e = &d.edges[n];
        let owner = Owner::Edge(n);
        let dash = e.class.contains("dash") || e.class.contains("return");
        let pts = self.route(e);
        let mut track = vec![];
        for w in pts.windows(2) {
            let ((x1, y1), (x2, y2)) = (w[0], w[1]);
            let steps = (x2 - x1).abs().max((y2 - y1).abs()).max(1);
            for i in 0..=steps {
                let (x, y) = (x1 + (x2 - x1) * i / steps, y1 + (y2 - y1) * i / steps);
                let level = y1 == y2;
                let mut ch = if level {
                    if dash { '╌' } else { '─' }
                } else if x1 == x2 {
                    if dash { '╎' } else { '│' }
                } else {
                    '·'
                };
                if let Some(Cell { ink: Ink::Ch(old), owner: Owner::Edge(other), part: Part::Wire }) = self.get(y, x).copied() {
                    let across = matches!(old, '│' | '╎') && level || matches!(old, '─' | '╌') && x1 == x2;
                    if other != n && across {
                        ch = '┼';
                    }
                }
                // Letters of frame names and notes aren't erased ("Agent Runtime" became "Agent Runti│e"). The dots pass through
                if !self.lettered(y, x) {
                    self.set(y, x, ch, owner, Part::Wire);
                }
                if track.last() != Some(&(y, x)) {
                    track.push((y, x));
                }
            }
        }
        for w in pts.windows(3) {
            let dir = |a: (i32, i32), b: (i32, i32)| ((b.0 - a.0).signum(), (b.1 - a.1).signum());
            let turn = match (dir(w[0], w[1]), dir(w[1], w[2])) {
                ((1, 0), (0, 1)) | ((0, -1), (-1, 0)) => '┐',
                ((1, 0), (0, -1)) | ((0, 1), (-1, 0)) => '┘',
                ((-1, 0), (0, 1)) | ((0, -1), (1, 0)) => '┌',
                ((-1, 0), (0, -1)) | ((0, 1), (1, 0)) => '└',
                _ => continue,
            };
            if !self.lettered(w[1].1, w[1].0) {
                self.set(w[1].1, w[1].0, turn, owner, Part::Wire);
            }
        }
        self.tracks.push(track);
    }

    /// A letter of a note or a name: lines, their corners and heads go under it (the count "17" read "1┐").
    fn lettered(&self, r: i32, c: i32) -> bool {
        matches!(self.get(r, c), Some(Cell { part: Part::Note | Part::Name, .. }))
    }

    fn is_node(&self, r: i32, c: i32) -> bool {
        matches!(self.get(r, c), Some(Cell { owner: Owner::Node(_), .. }))
    }

    /// The line's name and arrowhead. Not written over boxes.
    fn name(&mut self, d: &Diagram, n: usize) {
        let e = &d.edges[n];
        let owner = Owner::Edge(n);
        let pts = self.route(e);
        self.tracks[n] = std::mem::take(&mut self.tracks[n]).into_iter().filter(|&(r, c)| !self.is_node(r, c)).collect();
        let Some(&[(x1, y1), (x2, y2)]) = pts.windows(2).last().and_then(|w| <&[(i32, i32); 2]>::try_from(w).ok()) else { return };
        let (dx, dy) = ((x2 - x1).signum(), (y2 - y1).signum());
        let (mut x, mut y) = (x2, y2);
        for _ in 0..(x2 - x1).abs().max((y2 - y1).abs()) {
            if !self.is_node(y, x) {
                break;
            }
            (x, y) = (x - dx, y - dy);
        }
        if !self.is_node(y, x) && !self.lettered(y, x) {
            let head = match (dx, dy) {
                (1, 0) => '►',
                (-1, 0) => '◄',
                (0, 1) => '▼',
                (0, -1) => '▲',
                _ => '•',
            };
            self.set(y, x, head, owner, Part::Head);
        }
        // A changed line carries its mark before its name, as archify writes it ("+ append entry")
        let label = e.change.map_or(e.label.clone(), |c| format!("{} {}", c.mark(), e.label).trim_end().to_string());
        if label.is_empty() {
            return;
        }
        // Look for a place where it fits uncut, longest segments first. If none, write it cut in the longest segment
        let mut runs: Vec<&[(i32, i32)]> = pts.windows(2).collect();
        runs.sort_by_key(|w| -(2 * (w[0].0 - w[1].0).abs() + (w[0].1 - w[1].1).abs()));
        let whole = runs.iter().filter(|w| w[0].1 != w[1].1 || (w[0].0 - w[1].0).abs() - 3 >= width(&label) as i32);
        for (w, must) in whole.map(|w| (*w, false)).chain(runs.first().map(|w| (*w, true))).collect::<Vec<_>>() {
            let ((x1, y1), (x2, y2)) = (w[0], w[1]);
            let (s, spots) = if y1 == y2 {
                let s = trim(&label, ((x2 - x1).abs() - 3).max(0) as usize);
                let c = x1.min(x2) + ((x2 - x1).abs() - width(&s) as i32) / 2 + 1;
                (s, vec![(y1 - 1, c), (y1 + 1, c), (y1, c)])
            } else {
                let s = trim(&label, 24);
                let (mid, w) = ((y1 + y2) / 2, width(&s) as i32);
                (s, vec![(mid, x1 + 2), (mid, x1 - 1 - w), (mid - 1, x1 + 2), (mid + 1, x1 + 2), (mid, x1)])
            };
            let last = spots.len() - 1;
            for (i, (r, c)) in spots.into_iter().enumerate() {
                let cells = || (0..width(&s) as i32).map(|k| self.get(r, c + k));
                // Not stuck to other names ("approved" and "tool error" read as "approvedtool error")
                let apart = [c - 1, c + width(&s) as i32].iter().all(|&k| self.get(r, k).is_none_or(|x| !matches!(x.part, Part::Name | Part::Note)));
                let empty = apart && cells().all(|x| x.is_none_or(|x| matches!(x.part, Part::Life | Part::Frame)));
                let over = must && i == last && width(&s) > 1 && cells().all(|x| x.is_none_or(|x| !matches!(x.owner, Owner::Node(_)) && x.part != Part::Name));
                if !s.is_empty() && r >= 0 && c >= 0 && (empty || over) {
                    return self.write(r, c, &s, owner, Part::Name);
                }
            }
        }
    }

    /// The length per column at which box and line names mostly fit uncut.
    pub fn readable(d: &Diagram) -> f64 {
        let nodes = d.nodes.iter().filter(|n| n.rect[3] >= 20.0).map(|n| n.rect[2] / (width(&n.label) as f64 + 2.5));
        // Some lines are short, so don't shrink too much for the line names
        let level = |p: &[(f64, f64)]| (p[0].1 == p[1].1).then(|| (p[0].0 - p[1].0).abs());
        let edges = d
            .edges
            .iter()
            .filter(|e| !e.label.is_empty())
            .filter_map(|e| e.points.windows(2).filter_map(level).max_by(f64::total_cmp).map(|len| len / (width(&e.label) as f64 + 5.0)))
            .map(|per| per.max(5.5));
        // Don't enlarge everything to fit one long name
        let mut all: Vec<f64> = nodes.chain(edges).collect();
        all.sort_by(f64::total_cmp);
        all.get(all.len() / 5).copied().unwrap_or(8.0).clamp(3.5, 8.0)
    }

    pub fn text(&self) -> Vec<String> {
        let b = self.bounds;
        (b.top..=b.bottom)
            .map(|r| {
                let s: String = (b.left..=b.right)
                    .filter_map(|c| match self.get(r, c).map(|x| x.ink) {
                        Some(Ink::Ch(ch)) => Some(ch),
                        Some(Ink::Tail) => None,
                        None => Some(' '),
                    })
                    .collect();
                s.trim_end().to_string()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::square;
    use crate::svg::{read, tests::{boxed, page, three, wire}};

    #[test]
    fn full_width_letters_are_whole_and_boxes_are_not_broken() {
        let d = three();
        for cols in [40, 60, 90, 140, 300] {
            let c = Canvas::new(&d, square(d.area[2] / cols as f64));
            for (&(r, x), cell) in &c.cells {
                let next = c.get(r, x + 1).map(|n| n.ink);
                let whole = matches!(cell.ink, Ink::Ch(ch) if wide(ch) == 2);
                assert_eq!(next == Some(Ink::Tail), whole, "{cols} {r} {x} {:?}", cell.ink);
            }
            for (n, s) in c.spans.iter().enumerate() {
                for (r, x) in [(s.top, s.left), (s.top, s.right), (s.bottom, s.left), (s.bottom, s.right)] {
                    assert_eq!(c.get(r, x).unwrap().owner, Owner::Node(n), "{cols}");
                }
            }
            let all = c.text().join("\n");
            assert!(all.contains('►'), "{cols}\n{all}");
            assert!(cols < 60 || all.contains("待ち受け"), "{cols}\n{all}");
        }
    }

    #[test]
    fn names_that_dont_fit_say_so() {
        let all = Canvas::new(&three(), square(9.0)).text().join("\n");
        assert!(all.contains("とても長い名前") && all.contains('…'), "{all}");
        let per = Canvas::readable(&three());
        assert!((3.5..=8.0).contains(&per));
        let all = Canvas::new(&three(), (4.0, 14.0)).text().join("\n");
        assert!(all.contains("とても長い名前の、箱に入らない箱"), "{all}");
    }

    #[test]
    fn a_box_says_when_rows_are_left_out() {
        // A name in two lines, in a box with room for one
        let b = boxed("a", 40, 40, "X").replace(r#"y="70" text-anchor="middle">X</text>"#, r#"text-anchor="middle"><tspan x="120" y="62">Transaction</tspan><tspan x="120" y="79">reconciliation</tspan></text>"#);
        let d = read(&page(900, 400, &b)).unwrap();
        let t = Canvas::new(&d, (9.0, 20.0)).text();
        assert!(t.join("\n").contains("Transaction") && t.last().unwrap().ends_with("…┘"), "{t:?}");
        let t = Canvas::new(&d, (9.0, 10.0)).text();
        assert!(t.join("\n").contains("reconciliation") && !t.join("\n").contains('…'), "{t:?}");
    }

    #[test]
    fn three_words_of_a_row_all_stay() {
        let row = r#"<text x="12" y="30">PK</text><text x="40" y="30">customer_id</text><text x="165" y="30" text-anchor="end">bigint</text>"#;
        let d = read(&page(900, 400, &boxed("a", 5, 1, "L").replace("<text data-node-label", &format!("{row}<text data-node-label")).replace("y=\"31\"", "y=\"12\""))).unwrap();
        let all = Canvas::new(&d, square(6.0)).text().join("\n");
        assert!(all.contains("PK") && all.contains("customer") && all.contains("bigint"), "{all}");
    }

    #[test]
    fn a_short_name_in_a_row_stays_whole_and_the_long_type_gives_way() {
        let row = r#"<text x="12" y="30">+</text><text x="40" y="30">talk</text><text x="165" y="30" text-anchor="end">Vec&lt;Talk&gt;</text>"#;
        let d = read(&page(900, 400, &boxed("a", 5, 1, "L").replace("<text data-node-label", &format!("{row}<text data-node-label")).replace("y=\"31\"", "y=\"12\""))).unwrap();
        let all = Canvas::new(&d, (9.0, 10.0)).text().join("\n");
        assert!(all.contains("+ talk Vec<Ta"), "{all}");
    }

    #[test]
    fn a_thin_box_is_a_bar_with_its_name_outside() {
        let d = read(&page(900, 400, r#"<g data-node-id="a" data-node-label="L"><rect x="300" y="90" width="200" height="14"/><text x="20" y="101">名前</text></g>"#)).unwrap();
        let t = Canvas::new(&d, square(9.0)).text();
        assert_eq!(t.len(), 1);
        assert!(t[0].contains("名前") && t[0].contains('█'), "{t:?}");
    }

    #[test]
    fn what_a_pull_request_changed_is_marked_without_color() {
        let mut d = three();
        (d.nodes[0].change, d.nodes[1].change) = (Some(Change::Added), Some(Change::Removed));
        (d.edges[0].change, d.edges[1].label, d.edges[1].change) = (Some(Change::Modified), String::new(), Some(Change::Removed));
        let all = Canvas::new(&d, square(9.0)).text().join("\n");
        // On the box's top border, and before the line's name (alone when the line has none)
        assert!(all.contains("┌[+]─") && all.contains("┌[−]─") && all.contains("~ 頼む"), "{all}");
        assert_eq!((all.matches('[').count(), all.matches('−').count(), all.matches("返す").count()), (2, 2, 1), "{all}");
        let plain = Canvas::new(&three(), square(9.0)).text().join("\n");
        assert!(!plain.contains(['[', '~', '−']) && plain.contains(" 頼む "), "{plain}");
        // A bar has no border: before its name
        let bar = r#"<g data-node-id="a" data-node-label="L" data-change="removed"><rect x="300" y="90" width="200" height="14"/><text data-node-label="" x="60" y="101">名前</text></g>"#;
        let t = Canvas::new(&read(&page(900, 400, bar)).unwrap(), square(9.0)).text();
        assert!(t.len() == 1 && t[0].contains("− 名前") && t[0].contains('█'), "{t:?}");
    }

    #[test]
    fn bars_that_round_to_one_row_each_keep_a_row() {
        let bar = |id: &str, x: i32, y: i32, label: &str| {
            format!(r#"<g data-node-id="{id}" data-node-label="{label}"><rect x="{x}" y="{y}" width="190" height="14"/><text data-node-label="" x="60" y="{}">{label}</text></g>"#, y + 11)
        };
        // The last one is on the same row as the one before it, further right
        let body = bar("inv", 300, 143, "Look up inventory") + &bar("disc", 300, 168, "Discount") + &bar("tax", 700, 168, "");
        let c = Canvas::new(&read(&page(1089, 308, &body)).unwrap(), square(1089.0 / 80.0));
        let rows: Vec<i32> = c.spans.iter().map(|s| s.top).collect();
        assert!(rows[0] < rows[1] && rows[1] == rows[2], "{rows:?}");
        let all = c.text().join("\n");
        assert!(all.contains("Look up inventory") && all.contains("Discount"), "{all}");
    }

    #[test]
    fn long_names_are_folded_where_there_is_room() {
        let d = read(&page(900, 400, &boxed("a", 40, 40, "Payment failure alert"))).unwrap();
        let all = Canvas::new(&d, (9.0, 10.0)).text().join("\n");
        assert!(all.contains("Payment failure") && all.contains("alert") && !all.contains('…'), "{all}");
        let low = Canvas::new(&d, (9.0, 20.0)).text().join("\n");
        assert!(low.contains("Payment") && low.contains('…'), "{low}");
        // If spare rows run short, only the last row is cut
        let d = read(&page(900, 400, &boxed("a", 40, 40, "とても長い名前がいくつもいくつも続いている箱の名前です"))).unwrap();
        for y in [6.0, 8.0, 12.0, 15.0, 20.0, 30.0] {
            let all = Canvas::new(&d, (9.0, y)).text();
            assert!(all.iter().all(|l| width(l) <= 24) && all.join("").contains("とても"), "{all:?}");
        }
    }

    #[test]
    fn a_lines_name_goes_where_it_isnt_cut() {
        let body = wire("e", "a", "b", "100,100;100,300;200,300;200,320", "a fairly long name") + &boxed("a", 20, 40, "A") + &boxed("b", 120, 320, "B");
        let all = Canvas::new(&read(&page(900, 500, &body)).unwrap(), square(9.0)).text().join("\n");
        assert!(all.contains("a fairly long name"), "{all}");
    }

    #[test]
    fn names_of_lines_dont_touch_each_other() {
        // The right line blocks the right side of "wxyz", so writing it on the left would stick it to "abcd"
        let body = wire("e", "a", "b", "100,100;100,300", "abcd") + &wire("f", "a", "b", "199,100;199,300", "wxyz") + &wire("g", "a", "b", "226,100;226,300", "")
            + &boxed("a", 20, 400, "A") + &boxed("b", 300, 400, "B");
        let all = Canvas::new(&read(&page(900, 500, &body)).unwrap(), square(9.0)).text().join("\n");
        assert!(all.contains("abcd") && all.contains("wxyz") && !all.contains("abcdwxyz"), "{all}");
    }

    #[test]
    fn a_level_line_from_a_boxs_side_doesnt_run_on_its_border() {
        // The middle of the boxes rounds to their bottom border's row
        let body = boxed("a", 40, 300, "A") + &boxed("b", 300, 300, "B") + &wire("e", "a", "b", "200,330;300,330", "");
        let all = Canvas::new(&read(&page(1080, 588, &body)).unwrap(), square(1080.0 / 110.0)).text().join("\n");
        assert!(!all.contains("┘─") && all.contains("│──") && all.contains("─►│"), "{all}");
    }

    #[test]
    fn a_line_doesnt_erase_a_title_it_crosses() {
        let body = r#"<text x="20" y="200">Agent Runtime</text>"#.to_string() + &wire("e", "a", "b", "80,100;80,300", "") + &boxed("a", 1, 1, "A") + &boxed("b", 300, 400, "B");
        let c = Canvas::new(&read(&page(900, 500, &body)).unwrap(), square(9.0));
        assert!(c.text().join("\n").contains("Agent Runtime"), "{}", c.text().join("\n"));
        assert!(c.tracks[0].len() > 8, "the dots pass over text too: {}", c.tracks[0].len());
    }

    #[test]
    fn a_corner_or_a_head_doesnt_write_over_a_note() {
        let body = r#"<text x="300" y="104">17</text>"#.to_string() + &wire("e", "a", "b", "200,100;306,100;306,300", "") + &boxed("a", 40, 70, "A") + &boxed("b", 230, 300, "B");
        let all = Canvas::new(&read(&page(900, 500, &body)).unwrap(), square(9.0)).text().join("\n");
        assert!(all.contains("17"), "{all}");
        let body = r#"<text x="372" y="104">Res</text>"#.to_string() + &wire("e", "a", "b", "200,100;400,100", "") + &boxed("a", 40, 70, "A") + &boxed("b", 400, 70, "B");
        let all = Canvas::new(&read(&page(900, 500, &body)).unwrap(), square(9.0)).text().join("\n");
        assert!(all.contains("Res"), "{all}");
    }

    #[test]
    fn a_title_whose_head_is_under_a_box_moves_out_unless_another_box_is_there() {
        let note = r#"<text x="150" y="40">Planning loop</text>"#;
        let d = read(&page(900, 400, &(boxed("a", 20, 20, "A") + note))).unwrap();
        let all = Canvas::new(&d, square(9.0)).text().join("\n");
        assert!(all.contains("Planning loop"), "{all}");
        let d = read(&page(900, 400, &(boxed("a", 20, 20, "A") + &boxed("b", 215, 20, "B") + note))).unwrap();
        let all = Canvas::new(&d, square(9.0)).text().join("\n");
        assert!(!all.contains("Planning loop") && !all.contains("│Pl") && !all.contains("nin"), "not split between the boxes: {all}");
    }

    #[test]
    fn a_note_with_a_box_over_its_middle_isnt_left_in_scraps() {
        let note = |y: i32| format!(r#"<text x="250" y="{y}">a note running under the box</text>"#);
        // The row above is free: it goes there whole
        let d = read(&page(900, 400, &(note(60) + &boxed("a", 300, 60, "A")))).unwrap();
        let all = Canvas::new(&d, square(9.0)).text().join("\n");
        assert!(all.contains("a note running under the box"), "{all}");
        // A tall box: cut before it
        let d = read(&page(900, 400, &(note(120) + &boxed("a", 300, 60, "A").replace(r#"height="60""#, r#"height="200""#)))).unwrap();
        let all = Canvas::new(&d, square(9.0)).text().join("\n");
        assert!(all.contains("a n…") && !all.contains("box"), "{all}");
    }

    #[test]
    fn a_participant_that_is_working_has_a_bar_on_its_lifeline() {
        let body = boxed("a", 20, 20, "A") + r#"<line x1="100" y1="80" x2="100" y2="400"/><rect x="95" y="150" width="10" height="100" rx="3" class="c-mask"/><rect x="95" y="150" width="10" height="100" rx="3" class="c-backend"/><rect x="300" y="300" width="200" height="12" class="c-lane"/>"#;
        let d = read(&page(900, 500, &body)).unwrap();
        assert_eq!(d.bars.len(), 1, "the mask and the wide rect aren't bars");
        let c = Canvas::new(&d, square(9.0));
        let col: String = (c.row(0.0)..=c.row(500.0)).map(|r| match c.get(r, c.col(100.0)) { Some(Cell { ink: Ink::Ch(ch), .. }) => *ch, _ => ' ' }).collect();
        assert!(col.contains("┊┃") && col.contains("┃┊"), "{col}");
    }

    #[test]
    fn notes_on_a_row_dont_write_over_each_other() {
        let d = read(&page(900, 400, &(r#"<text x="20" y="20">一つめの長い言葉</text><text x="60" y="20">二つめ</text>"#.to_string() + &boxed("a", 1, 100, "A")))).unwrap();
        assert!(Canvas::new(&d, square(9.0)).text()[0].contains("一つめの長い言葉 二つめ"));
    }

    #[test]
    fn a_long_note_says_it_is_cut() {
        let d = read(&page(900, 400, &(format!(r#"<text x="20" y="20">{}</text>"#, "a".repeat(70)) + &boxed("a", 1, 100, "A")))).unwrap();
        let top = &Canvas::new(&d, square(4.0)).text()[0];
        assert!(top.ends_with('…') && width(top.trim()) == 60, "{top}");
    }

    #[test]
    fn a_track_goes_from_one_box_to_the_other_outside_them() {
        let c = Canvas::new(&three(), square(9.0));
        for t in &c.tracks {
            assert!(t.len() > 5);
            assert!(t.iter().all(|&(r, x)| !c.is_node(r, x)));
        }
    }

    #[test]
    fn what_is_far_outside_stays_near_the_diagram() {
        // A note at x=1e9 and a box 2e12 wide: archify's layout gone wrong, or a page made by hand
        let body = boxed("a", 1, 1, "A") + r#"<text x="1e9" y="20">far</text><text x="-1e9" y="1e9">far</text><g data-node-id="w"><rect x="-1e12" y="100" width="2e12" height="60"/></g>"#;
        let b = Canvas::new(&read(&page(900, 400, &body)).unwrap(), square(9.0)).bounds;
        assert!(b.left >= -101 && b.right <= 205 && b.top >= -23 && b.bottom <= 45, "{b:?}");
    }

    #[test]
    fn a_huge_diagram_is_drawn_coarser_not_with_billions_of_cells() {
        // 201 wide and 100000 tall at `--print 1000`: 2.5e8 cells as asked
        let tall = read(&page(201, 100000, &boxed("a", 0, 0, "A"))).unwrap();
        let per = square(201.0 / 1000.0);
        let s = step(&tall, per);
        assert!((201.0 / s.0) * (100000.0 / s.1) <= CELLS * 1.001 && s.1 == 2.0 * s.0, "{s:?}");
        let c = Canvas::new(&tall, per);
        assert!(c.per == per && c.spans[0].right - c.spans[0].left < 100, "the box 160 wide isn't 796 columns: {:?}", c.spans[0]);
        // A box reaching far outside counts as far as it can be drawn: an area beyond each side
        let far = read(&page(1000, 1000, r#"<g data-node-id="w"><rect x="-1e12" y="-1e12" width="3e12" height="3e12"/></g>"#)).unwrap();
        let s = step(&far, (0.5, 1.0));
        assert!((3000.0 / s.0) * (3000.0 / s.1) <= CELLS * 1.001, "{s:?}");
        // What a normal diagram asks for is what it gets
        assert_eq!(step(&three(), square(1.0)), square(1.0));
    }

    #[test]
    fn a_size_that_isnt_a_number_draws_at_the_readable_size() {
        let c = Canvas::new(&three(), (f64::NAN, f64::NAN));
        assert!(c.per.0.is_finite() && c.text().join("\n").contains("待ち受け"), "{:?}", c.text());
    }

    #[test]
    fn strange_geometry_doesnt_stop_it() {
        let body = wire("e", "a", "a", "1,1;1,1", "x") + &wire("f", "a", "a", "", "y") + &wire("g", "a", "a", "-90,5;-40,5;-40,-80", "外") + &boxed("a", -300, -300, "A");
        for cols in [1, 7, 900] {
            Canvas::new(&read(&page(900, 400, &body)).unwrap(), square(900.0 / cols as f64)).text();
        }
    }
}
