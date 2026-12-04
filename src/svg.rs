//! Takes the diagram's boxes, lines and text, with coordinates and owners, out of archify's HTML.

use crate::text::{clean, flat};
use crate::tr;
use html5gum::{DefaultEmitter, Token, Tokenizer};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Owner {
    Back,
    Node(usize),
    Edge(usize),
}

/// What a pull request did to a box or a line (archify's data-change).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    Added,
    Modified,
    Removed,
}

impl Change {
    /// None for "unchanged", and for a word archify doesn't write.
    fn of(s: &str) -> Option<Change> {
        match s {
            "added" => Some(Change::Added),
            "modified" => Some(Change::Modified),
            "removed" => Some(Change::Removed),
            _ => None,
        }
    }

    /// The mark on archify's badge.
    pub fn mark(self) -> char {
        match self {
            Change::Added => '+',
            Change::Modified => '~',
            Change::Removed => '−',
        }
    }

    /// archify's word for it.
    pub fn name(self) -> &'static str {
        match self {
            Change::Added => "added",
            Change::Modified => "modified",
            Change::Removed => "removed",
        }
    }
}

pub struct Node {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub sub: String,
    /// x, y, width, height
    pub rect: [f64; 4],
    pub change: Option<Change>,
}

pub struct Edge {
    pub key: String,
    pub from: usize,
    pub to: usize,
    pub label: String,
    pub class: String,
    pub points: Vec<(f64, f64)>,
    pub change: Option<Change>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Anchor {
    Start,
    Middle,
    End,
}

#[derive(Clone, Debug)]
pub struct Text {
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub anchor: Anchor,
    pub owner: Owner,
    pub label: bool,
    pub s: String,
}

#[derive(Clone)]
pub struct Source {
    pub path: String,
    pub line: usize,
    pub label: String,
}

pub struct View {
    pub label: String,
    pub note: String,
    pub focus: Vec<usize>,
}

#[derive(Default)]
pub struct Diagram {
    pub title: String,
    /// x, y, width, height
    pub area: [f64; 4],
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub texts: Vec<Text>,
    pub frames: Vec<[f64; 4]>,
    pub lines: Vec<[f64; 4]>,
    /// In a sequence diagram, the thin bars on the lifelines (while called and running)
    pub bars: Vec<[f64; 4]>,
    pub rev: Option<String>,
    /// The merge-base, in a diagram of a pull request: archify checks a removed box's sources there
    pub base: Option<String>,
    /// The sources that cite a whole file or a folder, not a line (box, which of its sources): opened at the top
    pub whole: HashSet<(usize, usize)>,
    pub sources: HashMap<usize, Vec<Source>>,
    pub views: Vec<View>,
}

impl Diagram {
    /// Whether it marks what a pull request changed.
    pub fn marked(&self) -> bool {
        self.nodes.iter().any(|n| n.change.is_some()) || self.edges.iter().any(|e| e.change.is_some())
    }

    /// The revision a box's code is cited at: the merge-base for a removed box, else the diagram's.
    pub fn rev_of(&self, n: usize) -> Option<&str> {
        let base = self.base.as_deref().filter(|_| self.nodes[n].change == Some(Change::Removed));
        base.or(self.rev.as_deref())
    }

    /// Every cited source with where it is read: (box, which of its sources), the revision, the source.
    pub fn cited(&self) -> Vec<((usize, usize), String, Source)> {
        let all = self.sources.iter().flat_map(|(&n, list)| list.iter().enumerate().map(move |(k, s)| (n, k, s)));
        // Not a whole file or folder: its first line isn't what it cites
        all.filter(|&(n, k, _)| !self.whole.contains(&(n, k))).filter_map(|(n, k, s)| Some(((n, k), self.rev_of(n)?.to_string(), s.clone()))).collect()
    }

    /// The boxes that cite no code, in a diagram about code (one with a revision); none in other diagrams.
    pub fn unsourced(&self) -> Vec<usize> {
        if self.rev.is_none() {
            return vec![];
        }
        (0..self.nodes.len()).filter(|n| self.sources.get(n).is_none_or(Vec::is_empty)).collect()
    }
}

/// A line whose two end boxes aren't numbered yet.
#[derive(Default)]
struct Wire {
    key: String,
    from: String,
    to: String,
    label: String,
    class: String,
    points: Vec<(f64, f64)>,
    change: Option<Change>,
}

#[derive(Clone)]
struct Level {
    tag: String,
    dx: f64,
    dy: f64,
    owner: Owner,
    skip: bool,
    /// Inside a marked part of a box (an ERD column, a class member), not the box itself
    part: bool,
}

/// Only finite numbers: "NaN" or "1e999" would make the canvas loop without end.
fn number(s: &str) -> Option<f64> {
    s.trim().trim_end_matches("px").parse().ok().filter(|n: &f64| n.is_finite())
}

/// The numbers in a string like "M 1 2 L 3 4".
fn numbers(s: &str) -> Vec<f64> {
    s.split(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'))).filter_map(|n| n.parse().ok()).filter(|n: &f64| n.is_finite()).collect()
}

/// A single straight line with no name.
fn straight(d: &str) -> Option<[f64; 4]> {
    let letters: String = d.chars().filter(|c| c.is_ascii_alphabetic()).collect();
    let n = numbers(d);
    match (letters.as_str(), n.as_slice()) {
        ("ML", &[x1, y1, x2, y2]) => Some([x1, y1, x2, y2]),
        ("MH", &[x1, y1, x2]) => Some([x1, y1, x2, y1]),
        ("MV", &[x1, y1, y2]) => Some([x1, y1, x1, y2]),
        _ => None,
    }
}

pub fn read(page: &str) -> Result<Diagram, String> {
    let mut d = Diagram::default();
    let mut stack: Vec<Level> = Vec::new();
    let mut ids: HashMap<String, usize> = HashMap::new();
    let mut boxes: Vec<Option<[f64; 4]>> = Vec::new();
    // Lines get their numbers once both end boxes have appeared
    let mut wires: Vec<Wire> = Vec::new();
    let mut wire_ids: HashMap<String, usize> = HashMap::new();
    let mut text: Option<Text> = None;
    let mut depth = 0usize; // how deep inside the diagram's svg we are
    let mut heading: Option<String> = None;
    let mut proof: Option<String> = None;
    let mut evidence = String::new(); // may be written before the diagram, so it's read last

    let mut emitter = DefaultEmitter::default();
    emitter.naively_switch_states(true);
    for token in Tokenizer::new_with_emitter(page, emitter) {
        let Ok(token) = token;
        match token {
            Token::StartTag(tag) => {
                let name = String::from_utf8_lossy(&tag.name).to_string();
                let at: HashMap<String, String> =
                    tag.attributes.iter().map(|(k, v)| (String::from_utf8_lossy(k).to_string(), String::from_utf8_lossy(v).to_string())).collect();
                let get = |k: &str| at.get(k).map(String::as_str).unwrap_or("");
                if depth == 0 {
                    if name == "h1" && d.title.is_empty() {
                        heading = Some(String::new());
                    } else if name == "script" && get("id") == "archify-source-evidence-data" {
                        proof = Some(String::new());
                    } else if name == "svg" && d.nodes.is_empty() {
                        // The canvas keeps what is drawn near this area, so the area itself is kept to a sane size
                        let v: Vec<f64> = numbers(get("viewbox")).into_iter().map(|n| n.clamp(-1e5, 1e5)).collect();
                        if v.len() == 4 && v[2] > 200.0 && v[3] > 0.0 {
                            d.area = [v[0], v[1], v[2], v[3]];
                            depth = 1;
                            stack = vec![Level { tag: name, dx: 0.0, dy: 0.0, owner: Owner::Back, skip: false, part: false }];
                        }
                    }
                    continue;
                }
                let mut now = stack.last().cloned().unwrap_or(Level { tag: String::new(), dx: 0.0, dy: 0.0, owner: Owner::Back, skip: false, part: false });
                now.tag = name.clone();
                let transform = get("transform");
                if let Some(rest) = transform.strip_prefix("translate(") {
                    let v = numbers(rest.split(')').next().unwrap_or(""));
                    now.dx += v.first().copied().unwrap_or(0.0);
                    now.dy += v.get(1).copied().unwrap_or(0.0);
                }
                let id = get("data-node-id");
                now.part = id.is_empty() && (now.part || at.contains_key("data-change"));
                if transform.contains("scale(")
                    || matches!(name.as_str(), "defs" | "style" | "script" | "title" | "desc" | "marker" | "pattern" | "symbol")
                    || at.contains_key("data-legend")
                    || at.contains_key("data-semantic-sigil")
                    // Buttons of the tree's page: "Expand all", and the − / + on a branch (its count of children stays)
                    || at.contains_key("data-tree-expand-all")
                    || get("class").contains("tree-toggle-glyph")
                    // The background-colored band under each line, not a line
                    || get("data-graph-role") == "automatic-crossover-underlay"
                    // The box's own change badge, a pill on its border: its mark is read from data-change, not as a row of the box.
                    // The badge of a marked part stays, in the part's row
                    || at.contains_key("data-change-badge") && matches!(now.owner, Owner::Node(_)) && !now.part
                {
                    now.skip = true;
                }
                if !id.is_empty() && !now.skip {
                    let n = *ids.entry(id.into()).or_insert_with(|| {
                        let label = flat(get("data-node-label"));
                        d.nodes.push(Node {
                            id: id.into(),
                            label: if label.is_empty() { flat(id) } else { label },
                            kind: get("data-node-kind").into(),
                            sub: flat(get("data-node-sublabel")),
                            change: Change::of(get("data-change")),
                            rect: [0.0; 4],
                        });
                        boxes.push(None);
                        d.nodes.len() - 1
                    });
                    now.owner = Owner::Node(n);
                }
                let from = get("data-edge-from");
                if !from.is_empty() && !now.skip {
                    let to = get("data-edge-to");
                    let key = [get("data-edge-id"), get("data-edge-key")].into_iter().find(|k| !k.is_empty()).map(String::from).unwrap_or(format!("{from}>{to}"));
                    let n = *wire_ids.entry(key.clone()).or_insert_with(|| {
                        wires.push(Wire { key, from: from.into(), to: to.into(), ..Default::default() });
                        wires.len() - 1
                    });
                    if wires[n].label.is_empty() {
                        wires[n].label = flat(get("data-edge-label"));
                    }
                    wires[n].change = wires[n].change.or(Change::of(get("data-change")));
                    now.owner = Owner::Edge(n);
                }
                let num = |k: &str| number(get(k)).unwrap_or(0.0);
                if name == "tspan"
                    && let Some(t) = &mut text {
                        if t.s.trim().is_empty() {
                            if let Some(x) = number(get("x")) {
                                t.x = x + now.dx;
                            }
                            if let Some(y) = number(get("y")) {
                                t.y = y + now.dy;
                            }
                        } else if at.contains_key("dy") || at.contains_key("y") || at.contains_key("x") {
                            let mut next = t.clone();
                            next.s.clear();
                            if let Some(x) = number(get("x")) {
                                next.x = x + now.dx;
                            }
                            let dy = get("dy");
                            next.y = match number(get("y")) {
                                Some(y) => y + now.dy,
                                // "1.2em" without "em": numbers() would read "1.2e" and fail
                                None => t.y + numbers(&dy.replace("em", "")).first().copied().unwrap_or(0.0) * if dy.contains("em") { t.size } else { 1.0 },
                            };
                            keep(&mut d.texts, std::mem::replace(t, next));
                        } else if number(get("dx")).is_some_and(|dx| dx > 0.0) && !t.s.ends_with(' ') {
                            // Text continued with a space between (waterfall's "Wall-clock 1,200 ms" and "0 → 1,200 ms")
                            t.s.push(' ');
                        }
                    }
                if !now.skip {
                    let class = get("class");
                    match (name.as_str(), now.owner) {
                        ("rect", owner) if !get("width").contains('%') && !get("height").contains('%') => {
                            let r = [num("x") + now.dx, num("y") + now.dy, num("width"), num("height")];
                            match owner {
                                Owner::Node(n) if !class.contains("mask") && !class.contains("stack")
                                    && boxes[n].is_none_or(|b| r[2] * r[3] > b[2] * b[3]) => {
                                        boxes[n] = Some(r);
                                    }
                                Owner::Back if !class.contains("mask") && r[2] > 0.0 && r[2] <= 16.0 && r[3] >= 2.0 * r[2] => d.bars.push(r),
                                Owner::Back if !class.contains("mask") && r[2] > 60.0 && r[3] > 24.0 && r[2] * r[3] < 0.95 * d.area[2] * d.area[3] => d.frames.push(r),
                                _ => {}
                            }
                        }
                        ("path", Owner::Edge(n)) => {
                            let pts = get("data-composition-points");
                            if !pts.is_empty() && wires[n].points.is_empty() {
                                wires[n].points = pts
                                    .split(';')
                                    .filter_map(|p| p.split_once(','))
                                    .filter_map(|(x, y)| Some((number(x)? + now.dx, number(y)? + now.dy)))
                                    .collect();
                                // Return lines are dotted through stroke-dasharray, not class (sequence diagrams)
                                let dashed = if get("stroke-dasharray").is_empty() { "" } else { " dash" };
                                wires[n].class = format!("{class}{dashed}");
                            }
                        }
                        ("path", Owner::Back) => {
                            if let Some([a, b, c, e]) = straight(get("d")) {
                                d.lines.push([a + now.dx, b + now.dy, c + now.dx, e + now.dy]);
                            }
                        }
                        ("line", Owner::Back) => d.lines.push([num("x1") + now.dx, num("y1") + now.dy, num("x2") + now.dx, num("y2") + now.dy]),
                        ("text", owner) => {
                            text = Some(Text {
                                x: num("x") + now.dx,
                                y: num("y") + now.dy,
                                size: number(get("font-size")).unwrap_or(11.0),
                                anchor: match get("text-anchor") {
                                    "middle" => Anchor::Middle,
                                    "end" => Anchor::End,
                                    _ => Anchor::Start,
                                },
                                owner,
                                label: at.contains_key("data-node-label"),
                                s: String::new(),
                            })
                        }
                        _ => {}
                    }
                }
                if !tag.self_closing && !matches!(name.as_str(), "br" | "img" | "input" | "meta" | "link" | "hr") {
                    if name == "svg" {
                        depth += 1;
                    }
                    stack.push(now);
                }
            }
            Token::String(s) => {
                let s = String::from_utf8_lossy(&s);
                if let Some(h) = &mut heading {
                    h.push_str(&s);
                } else if let Some(p) = &mut proof {
                    p.push_str(&s);
                } else if depth > 0
                    && let (Some(t), Some(top)) = (&mut text, stack.last())
                        && (top.tag == "text" || top.tag == "tspan") {
                            t.s.push_str(&s);
                        }
            }
            Token::EndTag(tag) => {
                let name = String::from_utf8_lossy(&tag.name).to_string();
                if name == "h1"
                    && let Some(h) = heading.take() {
                        d.title = flat(&h);
                    }
                if name == "script"
                    && let Some(p) = proof.take() {
                        evidence = p;
                    }
                if depth == 0 {
                    continue;
                }
                if name == "text"
                    && let Some(t) = text.take() {
                        keep(&mut d.texts, t);
                    }
                if stack.iter().any(|l| l.tag == name) {
                    while let Some(l) = stack.pop() {
                        if l.tag == name {
                            break;
                        }
                    }
                    if name == "svg" {
                        depth -= 1;
                    }
                }
            }
            _ => {}
        }
    }
    if d.nodes.is_empty() || boxes.iter().any(Option::is_none) {
        return Err(tr!("archify の図として読めません（data-node-id の箱がない）", "can't read it as an archify diagram (no boxes with data-node-id)").into());
    }
    for (node, rect) in d.nodes.iter_mut().zip(&boxes) {
        node.rect = rect.unwrap_or_default();
    }
    let mut kept: HashMap<usize, usize> = HashMap::new();
    for (n, Wire { key, from, to, label, class, points, change }) in wires.into_iter().enumerate() {
        if let (Some(&from), Some(&to)) = (ids.get(&from), ids.get(&to)) {
            kept.insert(n, d.edges.len());
            d.edges.push(Edge { key, from, to, label, class, points, change });
        }
    }
    for t in &mut d.texts {
        if let Owner::Edge(n) = t.owner {
            t.owner = kept.get(&n).map_or(Owner::Back, |&n| Owner::Edge(n));
        }
    }
    read_evidence(&evidence, &mut d, &ids);
    if d.title.is_empty() {
        d.title = "archify".into();
    }
    Ok(d)
}

fn keep(texts: &mut Vec<Text>, mut t: Text) {
    t.s = flat(&t.s);
    if !t.s.is_empty() {
        texts.push(t);
    }
}

fn read_evidence(json: &str, d: &mut Diagram, ids: &HashMap<String, usize>) {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return };
    let Some(nodes) = v["nodes"].as_object() else { return };
    // The revisions go to git as arguments, so take only commit hashes.
    let hash = |r: &Value| r.as_str().filter(|r| (7..=64).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_hexdigit())).map(String::from);
    d.rev = hash(&v["repository"]["revision"]);
    d.base = hash(&v["repository"]["baseRevision"]);
    for (id, list) in nodes {
        let Some(&n) = ids.get(id) else { continue };
        let list = list.as_array().into_iter().flatten();
        let mut sources: Vec<Source> = vec![];
        for s in list {
            let Some(path) = s["path"].as_str() else { continue };
            if s["line"].as_u64().is_none() || s["kind"] == "directory" {
                d.whole.insert((n, sources.len()));
            }
            sources.push(Source { path: path.into(), line: s["line"].as_u64().unwrap_or(1) as usize, label: flat(s["label"].as_str().unwrap_or("")) });
        }
        if !sources.is_empty() {
            d.sources.insert(n, sources);
        }
    }
}

/// Written in the JSON but not readable from the HTML: a sign that archify's HTML shape changed.
/// How lines are drawn differs by diagram type (waterfall and timeline have no readable lines), so it's compared with the JSON.
pub fn doubt(d: &Diagram, data: &Value) -> Option<&'static str> {
    // Lines are what have from and to in the list of lines; its name differs by type. Not anywhere: a workflow's
    // semanticChecks.requiredEdges has from and to too, and isn't drawn
    fn lines(v: &Value) -> usize {
        let line = |l: &&Value| l["from"].is_string() && l["to"].is_string();
        ["connections", "edges", "messages", "flows", "transitions", "relationships"].iter().map(|k| v[k].as_array().map_or(0, |a| a.iter().filter(line).count())).sum()
    }
    fn cited(v: &Value) -> usize {
        match v {
            Value::Object(m) => m.iter().map(|(k, v)| usize::from(k == "sources" && v.as_array().is_some_and(|a| !a.is_empty())) + cited(v)).sum(),
            Value::Array(a) => a.iter().map(cited).sum(),
            _ => 0,
        }
    }
    // Fewer read than written: some went missing. More is fine (a line can be drawn in pieces).
    let drawn = d.edges.iter().filter(|e| !e.points.is_empty()).count();
    if drawn < lines(data) {
        return Some(if drawn == 0 { tr!("線が読めない", "can't read the lines") } else { tr!("読めない線がある", "can't read some lines") });
    }
    let read = d.sources.len();
    if read < cited(data) {
        return Some(if read == 0 { tr!("根拠のコードが読めない", "can't read the cited code") } else { tr!("読めない根拠がある", "can't read some of the cited code") });
    }
    None
}

/// Views aren't in the HTML. Added from the JSON.
pub fn add_views(d: &mut Diagram, data: &Value) {
    for v in data["meta"]["views"].as_array().into_iter().flatten() {
        let focus = v["focus"].as_array().into_iter().flatten().filter_map(|f| d.nodes.iter().position(|n| Some(n.id.as_str()) == f.as_str())).collect();
        d.views.push(View { label: flat(v["label"].as_str().unwrap_or("")), note: clean(v["note"].as_str().unwrap_or("")), focus });
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn boxed(id: &str, x: i32, y: i32, label: &str) -> String {
        format!(
            r#"<g data-node-id="{id}" data-node-label="{label}" data-node-kind="backend"><rect x="{x}" y="{y}" width="160" height="60" class="c-mask"/><rect x="{x}" y="{y}" width="160" height="60" class="c-backend"/><text data-node-label="" x="{}" y="{}" text-anchor="middle">{label}</text></g>"#,
            x + 80,
            y + 30
        )
    }

    pub fn wire(id: &str, from: &str, to: &str, points: &str, label: &str) -> String {
        format!(
            r#"<g data-edge-from="{from}" data-edge-to="{to}" data-edge-id="{id}" data-edge-label="{label}"><path data-composition-points="{points}" d="M 0 0" class="a-default"/></g>"#
        )
    }

    pub fn page(w: i32, h: i32, body: &str) -> String {
        format!(
            r#"<h1>題 &amp; <b>名</b></h1><svg viewBox="0 0 16 16"><rect/></svg><svg viewBox="0 0 {w} {h}"><defs><rect x="0" y="0" width="300" height="300"/></defs><rect x="0" y="0" width="{w}" height="{h}"/>{body}</svg>"#
        )
    }

    pub fn three() -> Diagram {
        read(&page(
            900,
            400,
            &[
                wire("ab", "a", "b", "200,70;400,70", "頼む"),
                wire("bc", "b", "c", "560,70;700,70;700,200", "書く"),
                wire("ba", "b", "a", "480,100;480,160;120,160;120,100", "返す"),
                boxed("a", 40, 40, "待ち受け"),
                boxed("b", 400, 40, "B"),
                boxed("c", 620, 200, "とても長い名前の、箱に入らない箱"),
            ]
            .concat(),
        ))
        .unwrap()
    }

    #[test]
    fn only_a_diagram_about_code_has_boxes_that_cite_none() {
        let mut d = three();
        assert!(d.unsourced().is_empty(), "a diagram with no revision isn't about code");
        d.rev = Some("r".into());
        d.sources.insert(0, vec![Source { path: "a.rs".into(), line: 1, label: "x".into() }]);
        d.sources.insert(1, vec![]);
        assert_eq!(d.unsourced(), [1, 2], "an empty list cites none too");
    }

    #[test]
    fn boxes_lines_and_the_title_are_read() {
        let d = three();
        assert_eq!(d.title, "題 & 名");
        assert_eq!(d.nodes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert_eq!(d.edges.iter().map(|e| (e.from, e.to, e.label.as_str())).collect::<Vec<_>>(), [(0, 1, "頼む"), (1, 2, "書く"), (1, 0, "返す")]);
        assert!(d.frames.is_empty(), "background rects and ones inside defs aren't taken as frames");
        assert_eq!(d.nodes[0].rect, [40.0, 40.0, 160.0, 60.0]);
    }

    #[test]
    fn what_a_pull_request_changed_is_read_from_boxes_and_lines() {
        // As archify writes it: data-change on the box, on a line's name or on its path; the badge with its glyph inside the box
        let changed = |b: String, change: &str, glyph: &str| {
            let badge = format!(r#"<g data-change-badge="{change}"><rect x="9" y="9" width="18" height="13" class="c-mask"/><text x="18" y="18">{glyph}</text></g></g>"#);
            b.replace("<g ", &format!(r#"<g data-change="{change}" "#)).replace("</g>", &badge)
        };
        // A marked column in a box left as it was
        let column = r#"<g data-er-row="1" data-change="added"><text x="700" y="250">ledger_ref</text><g data-change-badge="added"><text x="640" y="250">+</text></g></g></g>"#;
        let body = [
            changed(boxed("a", 40, 40, "A"), "added", "+"),
            changed(boxed("b", 400, 40, "B"), "removed", "−"),
            boxed("c", 620, 200, "C").replace("<g ", r#"<g data-change="unchanged" "#).replace("</g>", column),
            wire("ab", "a", "b", "200,70;400,70", "頼む").replace("<g ", r#"<g data-change="modified" "#),
            r#"<path data-edge-from="b" data-edge-to="c" data-edge-id="bc" data-change="removed" data-composition-points="560,70;700,70;700,200" d="M 0 0"/>"#.into(),
            wire("ba", "b", "a", "480,100;480,160", "返す"),
        ]
        .concat();
        let d = read(&page(900, 400, &body)).unwrap();
        assert_eq!(d.nodes.iter().map(|n| n.change).collect::<Vec<_>>(), [Some(Change::Added), Some(Change::Removed), None]);
        assert_eq!(d.edges.iter().map(|e| e.change).collect::<Vec<_>>(), [Some(Change::Modified), Some(Change::Removed), None]);
        // The box's own badge isn't one of its texts (it took a row from the names); a column's stays in its row
        let texts = |n| d.texts.iter().filter(|t| t.owner == Owner::Node(n)).map(|t| t.s.as_str()).collect::<Vec<_>>();
        assert_eq!([texts(0), texts(1), texts(2)], [vec!["A"], vec!["B"], vec!["C", "ledger_ref", "+"]]);
        assert_eq!(d.nodes[0].rect, [40.0, 40.0, 160.0, 60.0]);
        assert!(d.marked() && !three().marked());
    }

    #[test]
    fn a_line_to_a_box_that_isnt_there_is_left_out() {
        let d = read(&page(900, 400, &(wire("x", "a", "nobody", "0,0;9,9", "") + &wire("y", "a", "a", "0,0;9,9", "自") + &boxed("a", 1, 1, "A")))).unwrap();
        assert_eq!(d.edges.len(), 1);
        assert_eq!(d.edges[0].key, "y");
    }

    #[test]
    fn a_line_drawn_with_dashes_is_dashed() {
        let back = wire("r", "b", "a", "9,0;0,0", "返す").replace(r#"class="a-default""#, r#"class="a-default" stroke-dasharray="3,5""#);
        let d = read(&page(900, 400, &(boxed("a", 1, 1, "A") + &boxed("b", 300, 1, "B") + &wire("w", "a", "b", "0,0;9,0", "頼む") + &back))).unwrap();
        assert_eq!(d.edges.iter().map(|e| e.class.contains("dash")).collect::<Vec<_>>(), [false, true]);
    }

    #[test]
    fn lines_of_a_text_are_apart_and_a_late_place_counts() {
        let d = read(&page(900, 400, &boxed("a", 1, 1, "L").replace(">L</text>", r#">上<tspan x="1" dy="12">下</tspan></text>"#))).unwrap();
        assert_eq!(d.texts.iter().map(|t| t.s.as_str()).collect::<Vec<_>>(), ["上", "下"]);
        assert_eq!(d.texts[1].y, d.texts[0].y + 12.0);
        let d = read(&page(900, 400, r#"<g data-node-id="a"><rect x="300" y="90" width="200" height="14"/><text x="20"><tspan x="30" y="101">名前</tspan></text></g>"#)).unwrap();
        assert_eq!((d.texts[0].x, d.texts[0].y), (30.0, 101.0));
        assert_eq!(d.nodes[0].label, "a");
        let d = read(&page(900, 400, &(boxed("a", 1, 1, "A") + r#"<text x="20" y="300">1,200 ms<tspan dx="10">0 → 1,200 ms</tspan></text>"#))).unwrap();
        assert!(d.texts.iter().any(|t| t.s == "1,200 ms 0 → 1,200 ms"), "{:?}", d.texts.iter().map(|t| &t.s).collect::<Vec<_>>());
    }

    #[test]
    fn the_buttons_of_a_tree_are_not_part_of_it() {
        let ui = r#"<g data-tree-expand-all="" role="button"><rect x="32" y="18" width="87" height="24"/><text x="44" y="34">Expand all</text></g>
            <g data-tree-toggle="a"><path class="tree-toggle-glyph" d="M 519.85 123 H 526.15"/><path class="tree-toggle-glyph tree-toggle-plus" d="M 523 119.85 V 126.15"/>
            <g class="tree-toggle-count"><rect x="533.5" y="115.5" width="17.2" height="15"/><text x="542.1" y="126.6">9</text></g></g>"#;
        let d = read(&page(900, 400, &(boxed("a", 1, 1, "A") + ui))).unwrap();
        assert!(d.lines.is_empty() && d.frames.is_empty(), "{:?}", d.lines);
        assert_eq!(d.texts.iter().filter(|t| t.owner == Owner::Back).map(|t| t.s.as_str()).collect::<Vec<_>>(), ["9"]);
    }

    #[test]
    fn the_band_under_a_line_is_not_a_line() {
        let band = r#"<path data-graph-role="automatic-crossover-underlay" d="M 160 330 L 250 330" stroke="var(--mask)"/>"#;
        assert!(read(&page(900, 400, &(boxed("a", 1, 1, "A") + band))).unwrap().lines.is_empty());
    }

    #[test]
    fn a_tspan_goes_to_its_own_x_and_em_is_the_font_size() {
        let texts = r#"<text x="100" y="300"><tspan x="100" y="300">left</tspan><tspan x="600" y="300">right</tspan></text>
            <text x="100" y="350">a<tspan x="300">b</tspan></text><text x="20" y="200" font-size="10">上<tspan x="20" dy="1.5em">下</tspan></text>"#;
        let d = read(&page(900, 400, &(boxed("a", 1, 1, "A") + texts))).unwrap();
        let at = |s: &str| d.texts.iter().find(|t| t.s == s).map(|t| (t.x, t.y));
        assert_eq!([at("left"), at("right"), at("a"), at("b"), at("下")], [(100.0, 300.0), (600.0, 300.0), (100.0, 350.0), (300.0, 350.0), (20.0, 215.0)].map(Some));
    }

    #[test]
    fn evidence_comes_before_the_diagram_or_after_it() {
        let proof = r#"<script id="archify-source-evidence-data" type="application/json">{"repository":{"revision":"abc1234"},"nodes":{"a":[{"path":"f.rs","line":3,"label":"根拠 <b>"}]}}</script>"#;
        let body = page(900, 400, &boxed("a", 1, 1, "A"));
        for p in [format!("{proof}{body}"), format!("{body}{proof}")] {
            let d = read(&p).unwrap();
            assert_eq!(d.rev.as_deref(), Some("abc1234"));
            assert_eq!((d.sources[&0][0].path.as_str(), d.sources[&0][0].line, d.sources[&0][0].label.as_str()), ("f.rs", 3, "根拠 <b>"));
            assert!(d.views.is_empty());
        }
        // A source with no line, or a folder, cites no line: its first line isn't read as what it says
        let whole = proof.replace(r#"{"path":"f.rs","line":3,"label":"根拠 <b>"}"#, r#"{"path":"f.rs","line":3},{"path":"g.rs"},{"path":"src","kind":"directory","line":1}"#);
        let d = read(&format!("{whole}{body}")).unwrap();
        assert_eq!(d.sources[&0].len(), 3);
        assert_eq!(d.cited().into_iter().map(|(at, _, s)| (at, s.path)).collect::<Vec<_>>(), [((0, 0), "f.rs".to_string())]);
        for bad in ["--open-files-in-pager=touch x", "日本語の版です日本語", "abc", "HEAD", "abc1234 x"] {
            let p = format!(r#"<script id="archify-source-evidence-data" type="application/json">{{"repository":{{"revision":"{bad}"}},"nodes":{{"a":[]}}}}</script>{body}"#);
            assert!(read(&p).unwrap().rev.is_none(), "{bad}");
        }
        let none = read(&body).unwrap();
        assert!(none.rev.is_none() && none.sources.is_empty() && none.views.is_empty());
    }

    #[test]
    fn a_removed_box_is_cited_at_the_merge_base_when_the_page_has_one() {
        let proof = |repo: &str| format!(r#"<script id="archify-source-evidence-data" type="application/json">{{"repository":{{{repo}}},"nodes":{{"a":[{{"path":"f.rs","line":3}}],"b":[{{"path":"g.rs","line":1}}]}}}}</script>"#);
        let body = page(900, 400, &(boxed("a", 1, 1, "A").replace("<g ", r#"<g data-change="removed" "#) + &boxed("b", 300, 1, "B").replace("<g ", r#"<g data-change="modified" "#)));
        let d = read(&(proof(r#""revision":"abc1234","baseRevision":"def5678""#) + &body)).unwrap();
        assert_eq!((d.rev_of(0), d.rev_of(1)), (Some("def5678"), Some("abc1234")), "only the removed box");
        let mut cited: Vec<_> = d.cited().into_iter().map(|(at, rev, s)| (at, rev, s.path)).collect();
        cited.sort();
        assert_eq!(cited, [((0, 0), "def5678".to_string(), "f.rs".to_string()), ((1, 0), "abc1234".to_string(), "g.rs".to_string())]);
        // Without one, or with one that isn't a commit hash (it goes to git as an argument), the diagram's revision
        for repo in [r#""revision":"abc1234""#, r#""revision":"abc1234","baseRevision":"--help""#, r#""revision":"abc1234","baseRevision":"HEAD""#] {
            assert_eq!(read(&(proof(repo) + &body)).unwrap().rev_of(0), Some("abc1234"), "{repo}");
        }
        let none = read(&(proof(r#""url":"x""#) + &body)).unwrap();
        assert!(none.rev_of(0).is_none() && none.cited().is_empty());
    }

    #[test]
    fn views_come_from_the_json() {
        let mut d = three();
        add_views(&mut d, &serde_json::json!({"meta": {"views": [{"label": "見", "note": "n", "focus": ["a", "c", "none"]}]}}));
        assert_eq!((d.views[0].label.as_str(), d.views[0].focus.as_slice()), ("見", [0usize, 2].as_slice()));
    }

    #[test]
    fn a_changed_archify_page_is_doubted() {
        let ok = page(900, 400, &(boxed("a", 1, 1, "A") + &boxed("b", 300, 1, "B") + &wire("w", "a", "b", "0,0;9,9", "")));
        let joined = serde_json::json!({"connections": [{"from": "a", "to": "b"}]});
        assert_eq!(doubt(&read(&ok).unwrap(), &joined), None);
        for broken in [ok.replace("data-edge-to", "data-edge-target"), ok.replace("data-composition-points", "data-points")] {
            assert_eq!(doubt(&read(&broken).unwrap(), &joined), Some("線が読めない"), "{broken}");
        }
        // For types without lines (timeline, waterfall), having no lines isn't a cause for doubt
        let alone = page(900, 400, &boxed("a", 1, 1, "A"));
        assert_eq!(doubt(&read(&alone).unwrap(), &serde_json::json!({"events": [{"lane": "a"}]})), None);
        let cited = serde_json::json!({"nodes": [{"id": "a", "sources": [{"path": "f.rs", "line": 1}]}]});
        assert_eq!(doubt(&read(&alone).unwrap(), &cited), Some("根拠のコードが読めない"));
        assert_eq!(doubt(&read(&alone).unwrap(), &serde_json::json!({"nodes": [{"sources": []}]})), None);
    }

    #[test]
    fn some_lines_or_sources_missing_is_doubted_too() {
        let two = page(900, 400, &(boxed("a", 1, 1, "A") + &boxed("b", 300, 1, "B") + &wire("w", "a", "b", "0,0;9,9", "") + &wire("v", "b", "a", "", "")));
        let joined = serde_json::json!({"connections": [{"from": "a", "to": "b"}, {"from": "b", "to": "a"}]});
        assert_eq!(doubt(&read(&two).unwrap(), &joined), Some("読めない線がある"));
        // A line drawn in more pieces than written isn't a cause for doubt
        let all = read(&two.replace(r#"points="""#, r#"points="1,1;2,2""#)).unwrap();
        assert_eq!(doubt(&all, &joined), None);
        assert_eq!(doubt(&all, &serde_json::json!({"connections": [{"from": "a", "to": "b"}]})), None);
        // What isn't a list of lines doesn't count, even with from and to
        let checks = serde_json::json!({"edges": [{"from": "a", "to": "b"}], "semanticChecks": {"requiredEdges": [{"from": "a", "to": "b"}, {"from": "b", "to": "a"}, {"from": "a", "to": "a"}]}});
        assert_eq!(doubt(&all, &checks), None);
        let proof = r#"<script id="archify-source-evidence-data" type="application/json">{"nodes":{"a":[{"path":"f.rs","line":3}]}}</script>"#;
        let cited = serde_json::json!({"nodes": [{"id": "a", "sources": [{"path": "f.rs"}]}, {"id": "b", "sources": [{"path": "g.rs"}]}]});
        let both = page(900, 400, &(boxed("a", 1, 1, "A") + &boxed("b", 300, 1, "B"))) + proof;
        assert_eq!(doubt(&read(&both).unwrap(), &cited), Some("読めない根拠がある"));
        let all = read(&both.replace(r#""a":["#, r#""b":[{"path":"g.rs"}],"a":["#)).unwrap();
        assert_eq!(doubt(&all, &cited), None);
        assert_eq!(doubt(&all, &serde_json::json!({"nodes": [{"id": "a", "sources": [{"path": "f.rs"}]}]})), None);
    }

    #[test]
    fn numbers_that_arent_finite_are_not_read() {
        for s in ["NaN", "inf", "-Infinity", "1e999"] {
            assert_eq!(number(s), None, "{s}");
        }
        assert_eq!(numbers("M 1e999 2 L NaN 4"), [2.0, 4.0]);
        let d = read(&page(900, 400, &boxed("a", 1, 1, "A").replace(r#"width="160" height="60" class="c-backend""#, r#"width="NaN" height="60" class="c-backend""#))).unwrap();
        assert!(d.nodes[0].rect.iter().all(|n| n.is_finite()), "{:?}", d.nodes[0].rect);
        assert!(crate::canvas::Canvas::readable(&d).is_finite());
        assert!(read(&page(900, 400, &boxed("a", 1, 1, "A")).replace("0 0 900 400", "0 0 1e999 400")).is_err());
    }

    #[test]
    fn what_isnt_a_diagram_is_refused() {
        for p in ["", "<p>mine</p>", "<svg viewBox='0 0 900 400'></svg>", "<svg viewBox='0 0 900 400'><g data-node-id='a'></g></svg>"] {
            assert!(read(p).is_err(), "{p}");
        }
    }
}
