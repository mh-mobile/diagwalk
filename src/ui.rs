//! The screen.

use crate::canvas::{Canvas, Cell, Ink, Part};
use crate::code;
use crate::graph::{self, Lit, Way};
use crate::finish::Finish;
use crate::svg::{Change, Owner};
use crate::talk::{self, Place};
use crate::text::*;
use crate::tr;
use crate::view::{Mode, View};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

type Keys = Vec<(&'static str, &'static str)>;

fn main_keys() -> Keys {
    vec![
        (tr!("矢印", "arrows"), tr!("選ぶ", "select")),
        ("space", tr!("再生", "play")),
        ("n/b", tr!("1手", "step")),
        ("?", tr!("質問", "ask")),
        ("t", tr!("会話", "talk")),
        ("]", tr!("次の質問", "next question")),
        ("o", tr!("コード", "code")),
        ("/", tr!("検索", "search")),
        ("tab", tr!("次の図", "next diagram")),
        ("H", "HTML"),
        ("Q", tr!("まとめて終わる", "wrap up")),
        ("h", tr!("ほかのキー", "more keys")),
    ]
}

fn talk_keys() -> Keys {
    vec![
        ("↑↓", tr!("文を選ぶ", "pick a sentence")),
        ("enter", tr!("その文について聞く", "ask about it")),
        ("a", tr!("出てきた箱", "boxes named")),
        ("x", tr!("消す", "delete")),
        ("]", tr!("次の質問", "next question")),
        ("esc", tr!("図へ戻る", "back")),
    ]
}

fn finish_keys(f: &Finish) -> Keys {
    let mut list = vec![
        ("enter", if f.tells { tr!("終わって、会話にまとめの場所を知らせる", "finish, and tell the conversation where the summary is") } else { tr!("これで終わる", "finish") }),
        ("e", tr!("エディタで直す", "edit")),
        ("↑↓", tr!("動かす", "scroll")),
        ("q", tr!("まとめずに終わる", "quit without summary")),
        ("esc", tr!("図へ戻る", "back")),
    ];
    // Nothing to finish with or edit until the draft is there, and nothing to finish with when none could be made
    list.retain(|k| match k.0 {
        "enter" => f.can_finish(),
        "e" => f.done,
        _ => true,
    });
    list
}

/// While typing, keys go to the text: only these do something else.
fn typing_keys(what: char) -> Keys {
    let mut list = vec![("enter", if what == '/' { tr!("探す", "search") } else { tr!("送る", "send") })];
    if what != '/' {
        list.push(("tab", tr!("聞き方を変える", "how to ask")));
    }
    list.push(("esc", tr!("やめる", "cancel")));
    list
}

fn help_keys() -> Keys {
    vec![
        (tr!("矢印・クリック", "arrows, click"), tr!("箱や線を選ぶ（シーケンス図の ↑↓ は 1 手ずつ）", "pick a box or line (↑↓ step in a sequence)")),
        ("space", tr!("再生、停止", "play, pause")),
        ("n / b", tr!("次の手、前の手", "next step, previous step")),
        ("u / d", tr!("上流、下流をたどる", "follow upstream, downstream")),
        ("r", tr!("ここからの経路（矢印かクリックで行き先）", "route from here (arrows or a click for the end)")),
        ("/", tr!("箱や線を探す", "search boxes and lines")),
        ("v", tr!("見どころ（JSON から開いたとき）", "views (when opened from JSON)")),
        ("o", tr!("根拠のコードを読む", "read the cited code")),
        ("?", tr!("いま見ている箱や手について聞く（4 つまで同時に）", "ask about the box or step in view (4 at once)")),
        ("? tab", tr!("深く聞く。もう一度で、開いている隣の会話に聞く", "ask deep; tab again: ask the conversation, if open")),
        ("t", tr!("答えの文を選び、その文について聞く", "pick a sentence in an answer and ask about it")),
        ("] / [", tr!("質問のある場所を順に見る", "go through the places with questions")),
        ("a", tr!("答えに出てきた箱を光らせる", "light up the boxes named in the answer")),
        ("+ / - / 0", tr!("大きさ", "zoom")),
        ("f", tr!("全体を見る", "see the whole diagram")),
        (tr!("ドラッグ", "drag"), tr!("図を動かす（ホイールも）", "move the diagram (wheel too)")),
        ("PgUp / PgDn", tr!("右の欄を動かす（ホイールも）", "scroll the side panel (wheel too)")),
        ("tab / shift-tab", tr!("次の図、前の図", "next diagram, previous diagram")),
        ("H", tr!("いまの状態で HTML を開く", "open the HTML in this state")),
        ("P", tr!("HTML を ArtiTail に送る（~/.diagwalk/artitail-url に URL を書いたとき）", "send the HTML to ArtiTail (with its URL in ~/.diagwalk/artitail-url)")),
        ("Q", tr!("分かったことをまとめて終わる", "sum up what you learned and quit")),
        ("q", tr!("まとめずに終わる（問答は残る）", "quit without a summary (questions are kept)")),
        ("esc", tr!("全体の再生に戻る", "back to playing the whole diagram")),
    ]
}

/// w shows the file as it is now when it changed since the diagram (or when it is shown), and esc comes back from it first.
fn code_keys(v: &View) -> Keys {
    let now = v.code.as_ref().is_some_and(|c| c.now);
    let changed = v.code.as_ref().and_then(|c| v.d.sources.get(&v.at)?.get(c.source)).is_some_and(|s| v.since(v.at, &s.path));
    let mut keys = vec![
        ("↑/↓ u/d space/b", tr!("動かす", "scroll")),
        ("gg/G", tr!("先頭・末尾", "top/bottom")),
        ("r", tr!("根拠の行に戻る", "back to the cited line")),
        ("o", tr!("次の根拠", "next source")),
        ("?", tr!("ここを質問", "ask about this")),
    ];
    if now {
        keys.push(("esc", tr!("図の版へ", "back to the diagram's version")));
    } else {
        if changed {
            keys.push(("w", tr!("今のファイル", "the file now")));
        }
        keys.push(("esc", tr!("図へ戻る", "back")));
    }
    keys
}

/// On terminals that draw box-drawing characters full-width, use ASCII.
const PLAIN: &[(char, char)] = &[
    ('─', '-'), ('╌', '-'), ('┄', '-'), ('━', '='), ('│', '|'), ('╎', '|'), ('┊', ':'), ('┌', '+'), ('┐', '+'), ('└', '+'), ('┘', '+'), ('╭', '+'), ('╮', '+'), ('╰', '+'), ('╯', '+'),
    ('┼', '+'), ('●', '*'), ('•', '*'), ('►', '>'), ('◄', '<'), ('▲', '^'), ('▼', 'v'), ('→', '>'), ('←', '<'), ('·', '.'), ('█', '#'), ('…', '~'), ('▏', '|'), ('┃', '|'), ('↑', '^'), ('↓', 'v'), ('»', '>'), ('−', '-'),
];

fn rgb(c: Rgb) -> Color {
    Color::Rgb(c.0, c.1, c.2)
}

fn style(fg: Rgb, bg: Rgb) -> Style {
    Style::reset().fg(rgb(fg)).bg(rgb(bg))
}

pub struct Pen<'a> {
    pub buf: &'a mut Buffer,
    pub plain: bool,
}

impl Pen<'_> {
    fn put(&mut self, x: u16, y: u16, ch: char, s: Style) {
        if let Some(c) = self.buf.cell_mut((x, y)) {
            let ch = if self.plain { PLAIN.iter().find(|p| p.0 == ch).map_or(ch, |p| p.1) } else { ch };
            c.reset();
            c.set_char(ch).set_style(s);
        }
    }

    /// The number of columns written.
    fn write(&mut self, x: u16, y: u16, room: u16, s: &str, st: Style) -> u16 {
        let mut used = 0;
        for ch in s.chars() {
            let w = wide(ch) as u16;
            if w == 0 {
                continue;
            }
            if used + w > room {
                break;
            }
            self.put(x + used, y, ch, st);
            if w == 2 {
                self.put(x + used + 1, y, ' ', st);
            }
            used += w;
        }
        used
    }

    fn fill(&mut self, r: Rect, st: Style) {
        for y in r.top()..r.bottom() {
            for x in r.left()..r.right() {
                self.put(x, y, ' ', st);
            }
        }
    }
}

/// The list of names (the open diagram is number at, counting from 0), and that diagram.
pub fn draw(pen: &mut Pen, titles: &[String], at: usize, v: &mut View, finish: Option<&mut Finish>) {
    let all = *pen.buf.area();
    v.seen.hits.clear();
    v.seen.lines.clear();
    v.seen.mini = None;
    v.seen.caret = None;
    v.seen.link = None;
    if all.width < 50 || all.height < 14 {
        pen.fill(all, style(TEXT, BG));
        pen.write(1, 0, all.width.saturating_sub(1), tr!("50x14 以上に広げてください", "Make the window at least 50x14"), style(TEXT, BG));
        return;
    }
    pen.fill(all, style(TEXT, BG));
    let mut list = match &finish {
        Some(f) => finish_keys(f),
        _ if v.typing.is_some() => typing_keys(v.typing.as_ref().map_or('?', |t| t.0)),
        _ if v.code.is_some() => code_keys(v),
        _ if v.focus.is_some() => talk_keys(),
        _ => main_keys(),
    };
    // While the agent is pointing, esc goes back to where it was before being pointed
    if v.pointed.is_some() && finish.is_none() && v.typing.is_none() {
        for k in list.iter_mut().filter(|k| k.0 == "esc") {
            k.1 = tr!("元の所へ", "go back");
        }
    }
    // Before that (and before letting go of the pick), esc puts out the boxes a lit up
    if v.named().is_some() && finish.is_none() && v.typing.is_none() && v.code.is_none() {
        for k in list.iter_mut().filter(|k| k.0 == "esc") {
            k.1 = tr!("戻す", "undo");
        }
    }
    // tab is the next diagram only when there are others (while typing, it is how to ask)
    let foot = keys(&list, titles.len() > 1 || v.typing.is_some(), all.width);
    let body = Rect { x: 0, y: 1, width: all.width, height: all.height - 1 - foot.len() as u16 };
    head(pen, titles, at, all.width);
    for (i, line) in foot.iter().enumerate() {
        let y = body.bottom() + i as u16;
        pen.fill(Rect { x: 0, y, width: all.width, height: 1 }, style(MUTE, DARK));
        let mut x = 1;
        for (key, what) in line {
            x += pen.write(x, y, all.width - x, key, style(mix(TEXT, MUTE, 0.3), DARK)) + 1;
            x += pen.write(x, y, all.width.saturating_sub(x), what, style(MUTE, DARK)) + 2;
        }
    }
    if let Some(f) = finish {
        return finish_pane(pen, body, f);
    }
    // With room to the side, the explanation goes on the right. Otherwise below
    let side = body.width >= 112;
    let (map, panel) = if side {
        let w = (body.width / 4).clamp(38, 58);
        (Rect { width: body.width - w, ..body }, Rect { x: body.width - w, width: w, ..body })
    } else {
        let h = (body.height / 3).clamp(5, 13);
        (Rect { height: body.height - h, ..body }, Rect { y: body.bottom() - h, height: h, ..body })
    };
    v.seen.map = map;
    v.seen.panel = panel;
    if v.code.is_some() {
        code_pane(pen, map, v);
    } else {
        // The top row is the current state
        let below = if map.height > 3 { Rect { y: map.y + 1, height: map.height - 1, ..map } } else { map };
        picture(pen, below, v);
    }
    let edge = style(mix(LINE, BG, 0.65), BG);
    let inner = if side {
        for y in panel.top()..panel.bottom() {
            pen.put(panel.x, y, '│', edge);
        }
        Rect { x: panel.x + 2, width: panel.width - 3, ..panel }
    } else {
        for x in panel.left()..panel.right() {
            pen.put(x, panel.y, '─', edge);
        }
        Rect { x: 2, y: panel.y + 1, width: panel.width - 3, height: panel.height - 1 }
    };
    side_panel(pen, inner, v);
    if v.code.is_none() && map.height > 3 {
        let (what, how) = v.state();
        let color = if v.pointed.is_some() { hue("frontend") } else if v.mode == Mode::Play && v.play { hue("backend") } else { MARK };
        // How to leave it is the part to keep: on a narrow screen the state gets cut, not the esc
        let room = map.width.saturating_sub(2);
        let keep = (width(how) as u16 + 2).min(room);
        let x = map.x + 1 + pen.write(map.x + 1, map.y, room - keep, &format!(" {what} "), style(DARK, color).add_modifier(Modifier::BOLD));
        pen.write(x, map.y, (map.right()).saturating_sub(x), &format!(" {how} "), style(MUTE, BG));
    }
    if v.help {
        help_pane(pen, body);
    }
}

fn help_pane(pen: &mut Pen, body: Rect) {
    let help = help_keys();
    let (w, h) = (74.min(body.width), (help.len() as u16 + 4).min(body.height));
    let r = Rect { x: body.x + (body.width - w) / 2, y: body.y + (body.height - h) / 2, width: w, height: h };
    let bg = mix(BG, LINE, 0.16);
    pen.fill(r, style(TEXT, bg));
    pen.write(r.x + 2, r.y + 1, w - 4, &trim(tr!("キー（何か押すと閉じる）", "Keys (press any key to close)"), (w - 4) as usize), style(MUTE, bg));
    for (i, (key, what)) in help.iter().enumerate().take(h.saturating_sub(3) as usize) {
        let y = r.y + 3 + i as u16;
        if y < r.bottom() {
            pen.write(r.x + 2, y, 16, &trim(key, 16), style(MARK, bg).add_modifier(Modifier::BOLD));
            pen.write(r.x + 19, y, w.saturating_sub(21), &trim(what, w.saturating_sub(21) as usize), style(TEXT, bg));
        }
    }
}

fn finish_pane(pen: &mut Pen, r: Rect, f: &mut Finish) {
    let w = (r.width as usize - 4).min(100);
    let x = r.x + (r.width - w as u16) / 2;
    let dots = ".".repeat((f.clock * 2.0) as usize % 4);
    let title = match f.done {
        true if !f.can_finish() => tr!("下書きを作れなかった（e で自分で書ける。q でまとめずに終わる）", "No draft could be made (e to write one yourself, q to quit without a summary)").into(),
        true => tr!("分かったこと（確かめて、enter で終わる）", "What you learned (check it, then enter to finish)").into(),
        false => format!("{}{dots}", tr!("問答をまとめています", "Summing up the questions")),
    };
    pen.write(x, r.y + 1, w as u16, &trim(&title, w), style(MARK, BG).add_modifier(Modifier::BOLD));
    let lines: Vec<(String, bool)> = f.draft.lines().flat_map(|l| wrap(l, w).into_iter().map(move |s| (s, l.starts_with('#')))).collect();
    let room = r.height.saturating_sub(4) as usize;
    f.scroll = f.scroll.min(lines.len().saturating_sub(room));
    for (i, (s, heading)) in lines.iter().skip(f.scroll).take(room).enumerate() {
        let st = if *heading { style(TEXT, BG).add_modifier(Modifier::BOLD) } else { style(mix(TEXT, BG, 0.08), BG) };
        pen.write(x, r.y + 3 + i as u16, w as u16, s, st);
    }
}

fn head(pen: &mut Pen, titles: &[String], at: usize, w: u16) {
    pen.fill(Rect { x: 0, y: 0, width: w, height: 1 }, style(MUTE, DARK));
    // The open diagram's name is always shown whole. If they fit, every name whole. If not, other diagrams' names are shortened,
    // listed from the earlier diagrams as far as they fit, and the number that don't fit shown as "+N"
    let many = titles.len() > 1;
    let count = if many { format!("{}/{} ", at + 1, titles.len()) } else { String::new() };
    let room = (w as usize).saturating_sub(1 + width(&count));
    let all: usize = titles.iter().map(|t| width(t) + 3).sum();
    let more = if all <= room { 0 } else { 5 }; // room for " +NN"
    // Even the open diagram's name leaves room for it
    let names: Vec<String> = titles
        .iter()
        .enumerate()
        .map(|(i, t)| format!(" {} ", trim(t, if i == at { room.saturating_sub(2 + more) } else if all <= room { usize::MAX } else { 16 })))
        .collect();
    let mut first = at;
    let mut used = width(&names[at]);
    while first > 0 && used + 1 + width(&names[first - 1]) + more <= room {
        first -= 1;
        used += 1 + width(&names[first]);
    }
    let mut last = at;
    while last + 1 < names.len() && used + 1 + width(&names[last + 1]) + more <= room {
        last += 1;
        used += 1 + width(&names[last]);
    }
    let mut x = 1 + pen.write(1, 0, w.saturating_sub(1), &count, style(MUTE, DARK));
    for (i, name) in names.iter().enumerate().take(last + 1).skip(first) {
        let st = if i == at { style(TEXT, mix(DARK, LINE, 0.3)).add_modifier(Modifier::BOLD) } else { style(MUTE, DARK) };
        x += pen.write(x, 0, w.saturating_sub(x), name, st) + 1;
    }
    let hidden = titles.len() - (last + 1 - first);
    if hidden > 0 {
        pen.write(x, 0, w.saturating_sub(x), &format!("+{hidden}"), style(MUTE, DARK));
    }
}

fn keys(list: &[(&'static str, &'static str)], many: bool, w: u16) -> Vec<Vec<(&'static str, &'static str)>> {
    let mut lines = vec![vec![]];
    let mut used = 1;
    for &(k, what) in list.iter().filter(|k| many || k.0 != "tab") {
        let need = width(k) + 1 + width(what) + 2;
        if used + need > w as usize && used > 1 {
            lines.push(vec![]);
            used = 1;
        }
        used += need;
        lines.last_mut().expect("one at least").push((k, what));
    }
    lines
}

// --- Diagram ----------------------------------------------------------------

/// The length of one column and one row. Across, the whole diagram if names are mostly readable at that size;
/// down, the whole of it unless it gets squashed.
fn scale(v: &View, map: Rect) -> (f64, f64) {
    let (fit_w, fit_h) = (v.d.area[2] / (map.width as f64 - 2.0), v.d.area[3] / (map.height as f64 - 1.0));
    let x = if v.whole || fit_w <= v.readable * 1.9 {
        fit_w.max(v.readable * 0.65) // use a wide window widely
    } else if v.serial {
        fit_w.min(v.readable * 1.9) // across, as much of it as possible
    } else {
        v.readable * 1.15
    };
    // With a row longer than this, neighboring lines and boxes start to overlap
    let most = if v.serial { 19.0 } else { 24.0 };
    let y = if v.whole || fit_h <= most { fit_h.max(1.25 * x).max(8.0) } else { (2.0 * x).clamp(12.0, 20.0) };
    ((x / v.zoom).clamp(0.8, 400.0), (y / v.zoom).clamp(1.6, 800.0))
}

fn picture(pen: &mut Pen, map: Rect, v: &mut View) {
    let per = scale(v, map);
    v.canvas(per);
    let (c, b) = (v.drawn(), v.drawn().bounds);
    let (cw, ch, mw, mh) = (b.right - b.left + 1, b.bottom - b.top + 1, map.width as i32, map.height as i32);
    // A sequence diagram keeps its participants at the top even when moving down
    let pin = if v.serial && ch > mh { c.spans.iter().map(|s| s.bottom).max().unwrap_or(0) - b.top + 1 } else { 0 };
    let pin = if pin < mh - 4 { pin } else { 0 };
    let (focus_x, focus_y) = match v.step().map(|n| &v.d.edges[n].points) {
        Some(p) if !p.is_empty() => ((c.col(p[0].0) + c.col(p[p.len() - 1].0)) / 2, c.row(p[p.len() - 1].1)),
        _ if v.mode == Mode::Play => ((b.left + b.right) / 2, (b.top + b.bottom) / 2),
        _ => {
            let s = c.spans[v.at];
            ((s.left + s.right) / 2, (s.top + s.bottom) / 2)
        }
    };
    let place = |lo: i32, size: i32, room: i32, focus: i32| -> f64 {
        if size <= room { lo as f64 - ((room - size) / 2) as f64 } else { (focus - room / 2).clamp(lo, lo + size - room) as f64 }
    };
    let aim = (place(b.left, cw, mw, focus_x), if pin > 0 { (focus_y - (pin + mh) / 2).clamp(b.top, b.top + ch - mh) as f64 } else { place(b.top, ch, mh, focus_y) });
    if !v.free {
        v.aim = aim;
    }
    // Even when moved, at most half a screen outside the diagram (so turning the wheel on doesn't end in empty space)
    let edge = |lo: i32, hi: i32, room: i32| ((lo - room / 2) as f64, ((hi - room / 2).max(lo - room / 2)) as f64);
    let ((xl, xh), (yl, yh)) = (edge(b.left, b.right, mw), edge(b.top, b.bottom, mh));
    let cam = v.cam.get_or_insert(aim);
    (cam.0, cam.1) = (cam.0.clamp(xl, xh), cam.1.clamp(yl, yh));
    let cam = *cam;
    if v.free {
        v.aim = cam;
    }
    let (x0, y0) = (cam.0.round() as i32, cam.1.round() as i32);
    // When the participants are kept at the top, nothing above the diagram's top edge is shown (else the real ones would show again below the kept ones)
    let y0 = if pin > 0 { y0.max(b.top) } else { y0 };
    let (lit, glow, spot, marked) = (v.lit(), glow(v), v.step(), v.d.marked());
    let mut hits = vec![];
    let c = v.drawn();
    for y in 0..mh {
        let row = if y < pin { b.top + y } else { y0 + y };
        let mut x = 0;
        while x < mw {
            let col = x0 + x;
            let (sx, sy) = (map.x + x as u16, map.y + y as u16);
            let Some(cell) = c.get(row, col).copied() else {
                x += 1;
                continue;
            };
            let (mut fg, bg, bold) = paint(v, &cell, &lit, spot, marked);
            let mut ch = match cell.ink {
                Ink::Ch(ch) => ch,
                Ink::Tail => ' ', // a full-width character cut at the left edge
            };
            if wide(ch) == 2 && x + 1 >= mw {
                ch = ' ';
            }
            let mut strong = bold;
            if let (Some(&g), true) = (glow.get(&(row, col)), matches!(cell.part, Part::Wire | Part::Head | Part::Life | Part::Frame)) {
                if g >= 1.0 {
                    ch = '●';
                }
                fg = mix(fg, (255, 255, 255), if g >= 1.0 { 0.8 } else { 0.65 * g });
                strong = true;
            }
            let mut st = style(fg, bg);
            if strong {
                st = st.add_modifier(Modifier::BOLD);
            }
            pen.put(sx, sy, ch, st);
            let w = wide(ch).max(1) as i32;
            if w == 2 {
                pen.put(sx + 1, sy, ' ', st);
            }
            if cell.owner != Owner::Back {
                hits.extend((0..w as u16).map(|i| ((sx + i, sy), cell.owner)));
            }
            x += w;
        }
    }
    let over = cw > mw || ch > mh;
    v.seen.hits.extend(hits);
    marks(pen, map, v, (x0, y0), pin);
    // For a sequence diagram, the list on the right shows the whole
    if over && !v.serial && mw >= 56 && mh >= 14 {
        mini(pen, map, v, (x0, y0));
    }
}

/// Marks where questions were asked. Top-right corner for a box, the middle for a line.
fn marks(pen: &mut Pen, map: Rect, v: &mut View, (x0, y0): (i32, i32), pin: i32) {
    for place in talk::places(&v.talk) {
        let c = v.drawn();
        let (n, waiting) = talk::count(&v.talk, place);
        let s = if waiting { ["?.  ", "?.. ", "?..."][(v.beat * 3.0) as usize % 3].trim_end().to_string() } else { format!("?{n}") };
        let (r, col, owner) = match place {
            Place::Whole => continue,
            Place::Node(n) => (c.spans[n].top, c.spans[n].right - width(&s) as i32, Owner::Node(n)),
            Place::Edge(n) => {
                let Some(&(r, col)) = c.tracks[n].get(c.tracks[n].len() / 2) else { continue };
                (r, col - width(&s) as i32 / 2, Owner::Edge(n))
            }
        };
        let y = if r - c.bounds.top < pin { r - c.bounds.top } else { r - y0 };
        if y < 0 || y >= map.height as i32 || pin > 0 && r - c.bounds.top >= pin && y < pin {
            continue;
        }
        let here = v.place() == place;
        let st = if here { style(DARK, MARK) } else { style(MARK, mix(BG, MARK, 0.2)) }.add_modifier(Modifier::BOLD);
        for (i, ch) in s.chars().enumerate() {
            let x = col - x0 + i as i32;
            if x >= 0 && x < map.width as i32 {
                let p = (map.x + x as u16, map.y + y as u16);
                // On the right half of a full-width letter, the terminal would draw the letter over the mark: blank it
                if i == 0 && x > 0
                    && let Some(c) = pen.buf.cell_mut((p.0 - 1, p.1)).filter(|c| c.symbol().chars().next().is_some_and(|c| wide(c) == 2)) {
                        c.set_char(' ');
                    }
                pen.put(p.0, p.1, ch, st);
                v.seen.hits.insert(p, owner);
            }
        }
    }
}

/// The small overview at the bottom right.
fn mini(pen: &mut Pen, map: Rect, v: &mut View, (x0, y0): (i32, i32)) {
    let c = v.drawn();
    let b = c.bounds;
    let (cw, ch) = ((b.right - b.left + 1) as f64, (b.bottom - b.top + 1) as f64);
    let k = (cw / 24.0).max(ch / 9.0);
    let (w, h) = (((cw / k).ceil() as u16).clamp(6, 24), ((ch / k).ceil() as u16).clamp(3, 9));
    let r = Rect { x: map.right() - w - 1, y: map.bottom() - h, width: w, height: h };
    let (kx, ky) = (cw / w as f64, ch / h as f64);
    let (lit, marked) = (v.lit(), v.d.marked());
    let cells: Vec<(u16, u16, Rgb)> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| {
            let (cx, cy) = (b.left as f64 + (x as f64 + 0.5) * kx, b.top as f64 + (y as f64 + 0.5) * ky);
            let inside = cx >= x0 as f64 && cx < (x0 + map.width as i32) as f64 && cy >= y0 as f64 && cy < (y0 + map.height as i32) as f64;
            let base = if inside { mix(BG, LINE, 0.34) } else { mix(BG, LINE, 0.12) };
            let (hx, hy) = (kx / 2.0, ky / 2.0);
            let hit = c.spans.iter().position(|s| cx + hx > s.left as f64 && cx - hx <= s.right as f64 && cy + hy > s.top as f64 && cy - hy <= s.bottom as f64);
            let color = match hit {
                Some(n) if n == v.at && v.mode != Mode::Play => mix(box_hue(v, n, marked), TEXT, 0.4),
                Some(n) if lit.as_ref().is_none_or(|l| l.0.contains(&n)) => mix(base, box_hue(v, n, marked), 0.6),
                Some(_) => mix(base, LINE, 0.2),
                None => base,
            };
            (x, y, color)
        })
        .collect();
    for (x, y, color) in cells {
        pen.put(r.x + x, r.y + y, ' ', style(TEXT, color));
        v.seen.hits.remove(&(r.x + x, r.y + y));
    }
    v.seen.mini = Some((r, kx, ky));
}

/// archify's colors for what a pull request did.
fn tint(c: Change) -> Rgb {
    hue(match c {
        Change::Added => "backend",
        Change::Modified => "cloud",
        Change::Removed => "security",
    })
}

/// A box's color: its kind's. In a diagram that marks changes (marked), color means change, as in archify:
/// what was done to the box, and none for a box left as it was.
fn box_hue(v: &View, n: usize, marked: bool) -> Rgb {
    let b = &v.d.nodes[n];
    b.change.map_or(hue(if marked { "" } else { &b.kind }), tint)
}

fn paint(v: &View, cell: &Cell, lit: &Option<Lit>, spot: Option<usize>, marked: bool) -> (Rgb, Rgb, bool) {
    match cell.owner {
        Owner::Back => {
            let fg = match cell.part {
                Part::Frame => mix(LINE, BG, 0.72),
                // The bar while working is stronger than the dotted lifeline
                Part::Life if cell.ink == Ink::Ch('┃') => LINE,
                Part::Life => mix(LINE, BG, 0.6),
                _ => MUTE,
            };
            (fg, BG, false)
        }
        Owner::Node(n) => {
            let color = box_hue(v, n, marked);
            let on = lit.as_ref().is_none_or(|l| l.0.contains(&n));
            let picked = n == v.at && v.mode != Mode::Play;
            let bar = v.drawn().spans[n].top == v.drawn().spans[n].bottom;
            let bg = if bar { BG } else { mix(BG, color, if picked { 0.42 } else { 0.16 }) };
            let line = matches!(cell.part, Part::Border | Part::Bar);
            let fg = if line || cell.part == Part::Mark { color } else { TEXT };
            let fg = if picked { mix(fg, (255, 255, 255), 0.4) } else { fg };
            if on { (fg, bg, !line) } else { (mix(fg, BG, 0.52), mix(bg, BG, 0.6), false) }
        }
        Owner::Edge(n) => {
            let (class, change) = (&v.d.edges[n].class, v.d.edges[n].change);
            let color = if marked {
                change.map_or(LINE, tint)
            } else if class.contains("emphasis") {
                hue("backend")
            } else if class.contains("security") {
                hue("security")
            } else if class.contains("dash") {
                hue("database")
            } else {
                LINE
            };
            let (fade, strong) = match (v.playing_serial(), spot) {
                (true, Some(s)) if n > s => (0.5, false),
                (true, Some(s)) if n == s => (0.0, true),
                (true, _) => (0.22, false),
                _ if lit.as_ref().is_none_or(|l| l.1.contains(&n)) => (0.0, lit.is_some()),
                _ => (0.64, false),
            };
            let color = if cell.part == Part::Name { mix(color, TEXT, 0.7) } else { color };
            let color = if strong { mix(color, (255, 255, 255), 0.25) } else { color };
            (mix(color, BG, fade), BG, strong)
        }
    }
}

/// Where the flowing dots are, and how bright (1 is a dot; less than that, its tail).
fn glow(v: &View) -> std::collections::HashMap<(i32, i32), f64> {
    const TAIL: usize = 7;
    let c: &Canvas = v.drawn();
    let todo: Vec<(usize, f64)> = if v.playing_serial() {
        let (n, done) = v.now();
        // While paused, that step repeats
        let done = if v.play { done } else { (v.beat % 1.6) / 1.1 };
        if done < 1.0 { vec![(n, done)] } else { vec![] }
    } else {
        let lit = v.lit();
        (0..v.d.edges.len())
            .filter(|n| lit.as_ref().is_none_or(|l| l.1.contains(n)))
            .enumerate()
            .map(|(i, n)| {
                let size = c.tracks[n].len().max(8) as f64;
                // They flow as it plays (a paused diagram holds still). A sequence waits at its step while a box
                // is looked at, its clock stopped: they go on flowing
                let t = if v.play && v.serial && v.mode != Mode::Play { v.beat } else { v.clock };
                (n, ((t * 24.0 + i as f64 * 7.0) % (size + 8.0)) / size)
            })
            .collect()
    };
    let mut out = std::collections::HashMap::new();
    for (n, done) in todo {
        let track = &c.tracks[n];
        let head = (done * track.len() as f64) as usize;
        for tail in 0..TAIL {
            if let Some(p) = head.checked_sub(tail).and_then(|i| track.get(i)) {
                let g: &mut f64 = out.entry(*p).or_insert(0.0);
                *g = g.max(1.0 - tail as f64 / TAIL as f64);
            }
        }
    }
    out
}

// --- Explanation panel --------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Plain,
    Bold,
    Dim,
    Mark,
    /// The sentence picked in the Q&A
    Pick,
}

/// One row of the panel. For a Q&A row, its place in the Q&A.
struct Row {
    s: String,
    look: Look,
    item: Option<(usize, usize)>,
}

fn lines(v: &View, w: usize) -> Vec<Row> {
    let thread = talk::thread(&v.talk, v.place());
    let name = |n: usize| v.d.nodes[n].label.as_str();
    let colon = tr!("：", ": ");
    let mut out: Vec<(String, Look)> = vec![];
    // What the marks on the boxes and lines mean
    if v.d.marked() {
        out.push((tr!("+ 追加  ~ 変更  − 削除", "+ added  ~ changed  − removed").into(), Look::Dim));
    }
    let add = |out: &mut Vec<(String, Look)>, s: &str, look: Look| out.extend(wrap(s, w).into_iter().map(|l| (l, look)));
    let link = |n: usize| {
        let e = &v.d.edges[n];
        (format!("{} → {}", name(e.from), name(e.to)), e.label.clone())
    };
    // With code open, the panel is about the box whose code it is (as place() is)
    let (mode, step) = if v.code.is_some() { (&Mode::Near, None) } else { (&v.mode, v.step()) };
    match (mode, step) {
        (_, Some(n)) => {
            let (who, label) = link(n);
            out.push((format!("{} / {}", n + 1, v.d.edges.len()), Look::Dim));
            add(&mut out, &who, Look::Bold);
            add(&mut out, &label, Look::Plain);
            if v.serial && thread.is_empty() {
                out.push((String::new(), Look::Plain));
                for (i, e) in v.d.edges.iter().enumerate() {
                    let label = if e.label.is_empty() { link(i).0 } else { e.label.clone() };
                    out.push((format!("{} {:>2} {}", if i == n { '►' } else { ' ' }, i + 1, label), if i == n { Look::Mark } else if i < n { Look::Plain } else { Look::Dim }));
                }
            }
        }
        (Mode::View(n), _) => {
            let view = &v.d.views[*n];
            out.push((format!("{} {} / {}", tr!("見どころ", "View"), n + 1, v.d.views.len()), Look::Dim));
            add(&mut out, &view.label, Look::Bold);
            add(&mut out, &view.note, Look::Plain);
        }
        (Mode::Route(a, b), _) => {
            out.push((tr!("経路", "Route").into(), Look::Dim));
            match b {
                None => {
                    add(&mut out, &format!("{} →", name(*a)), Look::Bold);
                    out.push((tr!("矢印かクリックで、行き先を選ぶ", "pick where to go with the arrows or a click").into(), Look::Dim));
                }
                Some(b) => {
                    add(&mut out, &format!("{} → {}", name(*a), name(*b)), Look::Bold);
                    match graph::route(&v.d, *a, *b) {
                        None => out.push((tr!("線をたどって行けない", "no way there along the lines").into(), Look::Mark)),
                        Some((_, edges)) => {
                            for n in edges {
                                let (who, label) = link(n);
                                add(&mut out, &if label.is_empty() { who } else { format!("{who}{colon}{label}") }, Look::Plain);
                            }
                        }
                    }
                }
            }
        }
        (mode, _) => {
            match mode {
                Mode::Found(list, what) => out.push((if ja() { format!("{what} {} 個", list.len()) } else { format!("{what}: {}", list.len()) }, Look::Dim)),
                Mode::Reach(Way::Up) => out.push((tr!("上流：ここへ来るもの", "Upstream: what comes here").into(), Look::Dim)),
                Mode::Reach(Way::Down) => out.push((tr!("下流：ここから行くもの", "Downstream: where it goes").into(), Look::Dim)),
                _ => {}
            }
            let n = &v.d.nodes[v.at];
            add(&mut out, &n.label, Look::Bold);
            add(&mut out, &n.sub, Look::Dim);
            for (i, e) in v.d.edges.iter().enumerate().filter(|(_, e)| e.from == v.at || e.to == v.at) {
                let _ = i;
                let other = if e.from == v.at { format!("→ {}", name(e.to)) } else { format!("← {}", name(e.from)) };
                add(&mut out, &if e.label.is_empty() { other } else { format!("{other}{colon}{}", e.label) }, Look::Plain);
            }
        }
    }
    if *mode != Mode::Play {
        let list = v.d.sources.get(&v.at);
        for (i, s) in list.into_iter().flatten().enumerate() {
            if i == 0 {
                out.push((String::new(), Look::Plain));
                out.push((tr!("根拠（o で読む）", "Sources (o to read)").into(), Look::Dim));
            }
            let file = s.path.rsplit('/').next().unwrap_or(&s.path);
            let on = v.code.as_ref().is_some_and(|c| c.source == i);
            let since = if v.since(v.at, &s.path) { tr!(" 図のあとで変更", " changed since") } else { "" };
            add(&mut out, &format!("{} {file}:{}{since}  {}", if on { '►' } else { ' ' }, s.line, s.label), if on { Look::Mark } else { Look::Plain });
            // What the line says, so one pointing at a blank line or a `}` shows without opening it
            if let Some(line) = v.cited.get(&(v.at, i)) {
                out.push((trim(&format!("    {}", code::said(line)), w), Look::Dim));
            }
        }
        // In a diagram about code, a box that cites none says so: what it says wasn't checked against the code
        if v.d.unsourced().contains(&v.at) {
            out.push((String::new(), Look::Plain));
            out.push((tr!("根拠なし（コードの行を示していない）", "No sources (it cites no code)").into(), Look::Dim));
        }
    }
    let mut rows: Vec<Row> = out.into_iter().map(|(s, look)| Row { s, look, item: None }).collect();
    let plain = |rows: &mut Vec<Row>, s: String, look: Look| rows.push(Row { s, look, item: None });
    for (n, depth) in thread {
        let t = &v.talk[n];
        let pad = "  ".repeat(depth.min(4));
        let room = w.saturating_sub(pad.len()).max(8);
        let add = |rows: &mut Vec<Row>, s: &str, look: Look, item: Option<(usize, usize)>| {
            let look = if item.is_some() && v.focus == item { Look::Pick } else { look };
            rows.extend(wrap(s, room).into_iter().map(|l| Row { s: format!("{pad}{l}"), look, item }));
        };
        if depth == 0 {
            add(&mut rows, "", Look::Plain, None);
        }
        if let Some(quote) = t.parent.and_then(|(p, s)| v.talk[p].sentences().get(s).cloned()) {
            add(&mut rows, &format!("└ {}", trim(&quote, room.saturating_sub(2))), Look::Dim, None);
        }
        add(&mut rows, &format!("{} {}", if t.deep { crate::view::deep() } else { '?' }, t.q), Look::Mark, Some((n, 0)));
        if let Some(code) = &t.code {
            add(&mut rows, code, Look::Dim, None);
        }
        if let Some(w) = talk::was(t) {
            add(&mut rows, &if ja() { format!("元の場所：{w}（図から消えた）") } else { format!("Asked at: {w} (no longer in the diagram)") }, Look::Dim, None);
        }
        if t.chat {
            add(&mut rows, tr!("会話から", "from the conversation"), Look::Dim, None);
        }
        if !t.done && t.sent.is_some() {
            add(&mut rows, &format!("{}{}", tr!("会話で答えを待っている", "Waiting for the conversation"), ".".repeat((v.beat * 2.0) as usize % 4)), Look::Dim, None);
        } else if t.a.is_empty() && !t.done {
            let what = if t.reading.is_empty() { tr!("考えています", "Thinking").into() } else { format!("{}{}", tr!("読んでいます：", "Reading: "), v.repo.as_ref().map_or(t.reading.clone(), |r| t.reading.replace(&format!("{}/", r.display()), ""))) };
            add(&mut rows, &format!("{what}{}", ".".repeat((v.beat * 2.0) as usize % 4)), Look::Dim, None);
        }
        for (i, s) in t.sentences().iter().enumerate() {
            add(&mut rows, s, Look::Plain, (i < v.picks(n)).then_some((n, i + 1)));
        }
    }
    let m = v.mentioned();
    if !m.is_empty() && v.named().is_none() {
        plain(&mut rows, String::new(), Look::Plain);
        plain(&mut rows, if ja() { format!("t 文を選ぶ   a 出てきた箱 {} 個", m.len()) } else { format!("t sentences   a boxes named: {}", m.len()) }, Look::Dim);
    }
    let here = v.place();
    let others: usize = talk::places(&v.talk).into_iter().filter(|&p| p != here).map(|p| talk::count(&v.talk, p).0).sum();
    if others > 0 {
        plain(&mut rows, String::new(), Look::Plain);
        plain(&mut rows, if ja() { format!("ほかの場所に質問 {others} 件（] で移る）") } else { format!("{others} questions elsewhere (] to go)") }, Look::Dim);
    }
    rows
}

fn side_panel(pen: &mut Pen, r: Rect, v: &mut View) {
    // The typing field and notices are fixed at the bottom
    let mut under: Vec<(String, Look)> = vec![];
    // How many of under's rows are what was just said (they come last, at the panel's foot)
    let mut said = 0;
    if let Some((what, s)) = &v.typing {
        if let Some(quote) = v.from.and_then(|(n, i)| v.talk[n].sentences().get(i).cloned()) {
            under.push((format!("└ {}", trim(&quote, (r.width as usize).saturating_sub(2))), Look::Dim));
        }
        under.extend(wrap(&format!("{what} {s}▏"), r.width as usize).into_iter().map(|l| (l, Look::Mark)));
        let hint = match *what {
            '/' => tr!("enter 探す  esc やめる", "enter search  esc cancel"),
            c if c == crate::view::deep() && v.route.is_some() => tr!("enter 深く聞く（コードを読む。数十秒と、多めの利用枠）  tab 隣の会話に聞く  esc やめる", "enter ask deep (reads the code; tens of seconds, more usage)  tab to the conversation  esc cancel"),
            c if c == crate::view::deep() => tr!("enter 深く聞く（コードを読む。数十秒と、多めの利用枠）  tab ふつうに  esc やめる", "enter ask deep (reads the code; tens of seconds, more usage)  tab quick  esc cancel"),
            c if c == crate::view::chat() => tr!("enter 隣の会話に送る（会話の中で答え、ここにも付く）  tab ふつうに  esc やめる", "enter send to the conversation (it answers there, and here too)  tab quick  esc cancel"),
            _ => tr!("enter 聞く  tab 深く聞く  esc やめる", "enter ask  tab ask deep  esc cancel"),
        };
        // What was just said (why it wasn't sent) shows in place of the hint until the next key
        let (hint, look) = if v.say.is_empty() { (hint, Look::Dim) } else { (v.say.as_str(), Look::Mark) };
        under.extend(wrap(hint, r.width as usize).into_iter().map(|l| (l, look)));
    } else {
        // The agent is pointing. With the code open there's no state row on top, so show it here too
        if let Some((_, note)) = &v.pointed {
            let (what, how) = v.state();
            for (s, look) in [(what.as_str(), Look::Mark), (note.as_str(), Look::Bold), (how, Look::Dim)] {
                under.extend(wrap(s, r.width as usize).into_iter().filter(|l| !l.is_empty()).map(|l| (l, look)));
            }
        }
        if !v.say.is_empty() {
            let before = under.len();
            under.extend(wrap(&v.say, r.width as usize).into_iter().map(|l| (l, Look::Mark)));
            said = under.len() - before;
        }
    }
    let keep = under.len().min(r.height as usize);
    if let Some(url) = crate::artitail::link(&v.say).filter(|_| said > 0) {
        let rows = said.min(keep) as u16;
        v.seen.link = Some((Rect { y: r.y + r.height - rows, height: rows, ..r }, url.to_string()));
    }
    let cut = under.len() > keep;
    let mut under = under.split_off(under.len() - keep);
    // What is typed can be taller than the panel: its top is cut, and that shows
    if cut && let Some(first) = under.first_mut() {
        first.0 = format!("…{}", first.0.chars().skip(1).collect::<String>());
    }
    let room = (r.height as usize).saturating_sub(keep);
    let all = lines(v, r.width as usize);
    let most = all.len().saturating_sub(room);
    v.scroll = v.scroll.min(most);
    // With Q&A, from the end; otherwise from the top. The picked sentence and a sequence diagram's current step stay visible
    let talking = all.iter().any(|l| l.item.is_some());
    let last = |f: &dyn Fn(&Row) -> bool| all.iter().rposition(f);
    let picked = last(&|l| l.look == Look::Pick);
    let now = last(&|l| l.look == Look::Mark && l.s.starts_with('►'));
    let top = match (picked, now) {
        (Some(i), _) => {
            let first = all.iter().position(|l| l.look == Look::Pick).unwrap_or(i);
            let want = (first + i) / 2;
            want.saturating_sub(room / 2).min(most)
        }
        _ if talking => most - v.scroll,
        (_, Some(i)) if v.serial && v.code.is_none() && v.scroll == 0 => (i + 1).saturating_sub(room.saturating_sub(2)).min(most),
        _ => v.scroll,
    };
    let paint = |look: Look| match look {
        Look::Plain => style(mix(TEXT, BG, 0.08), BG),
        Look::Bold => style(TEXT, BG).add_modifier(Modifier::BOLD),
        Look::Dim => style(MUTE, BG),
        Look::Mark => style(MARK, BG).add_modifier(Modifier::BOLD),
        Look::Pick => style(TEXT, mix(BG, MARK, 0.28)),
    };
    for (i, row) in all.iter().skip(top).take(room).enumerate() {
        let y = r.y + i as u16;
        if row.look == Look::Pick {
            pen.fill(Rect { y, height: 1, ..r }, paint(Look::Pick));
        }
        pen.write(r.x, y, r.width, &trim(&row.s, r.width as usize), paint(row.look));
        if let Some(item) = row.item {
            v.seen.lines.insert(y, item);
        }
    }
    for (i, (s, look)) in under.iter().enumerate() {
        pen.write(r.x, r.y + (room + i) as u16, r.width, &trim(s, r.width as usize), paint(*look));
        if let Some(before) = s.split_once('▏').map(|p| p.0).filter(|_| v.typing.is_some()) {
            v.seen.caret = Some((r.x + width(before).min(r.width as usize - 1) as u16, r.y + (room + i) as u16));
        }
    }
    if most > 0 && room > 1 && r.height > 3 {
        let at = r.y + (top * (room - 1) / most) as u16;
        pen.put(r.right().min(pen.buf.area().right() - 1), at, '▏', style(LINE, BG));
    }
}

// --- Code ---------------------------------------------------------------------

fn code_pane(pen: &mut Pen, r: Rect, v: &mut View) {
    v.seen.code_rows = r.height.saturating_sub(1) as usize;
    let Some(c) = &v.code else { return };
    let Some(s) = v.d.sources.get(&v.at).and_then(|l| l.get(c.source)) else { return };
    let bar = mix(BG, LINE, 0.18);
    pen.fill(Rect { height: 1, ..r }, style(TEXT, bar));
    let rev = v.d.rev_of(v.at).unwrap_or("");
    let title = if c.now {
        format!(" {}:{}  {}", s.path, s.line, tr!("今のファイル（行はずれているかもしれない）", "the file now (the line may have moved)"))
    } else {
        let since = if v.since(v.at, &s.path) { tr!("（図の版。今のファイルは変わっている）", " (as of the diagram; the file has changed since)") } else { "" };
        format!(" {}:{}  {}{since}", s.path, s.line, &rev[..rev.len().min(8)])
    };
    pen.write(r.x, r.y, r.width, &trim(&title, r.width as usize), style(TEXT, bar).add_modifier(Modifier::BOLD));
    let lines = match &c.lines {
        Ok(l) => l,
        Err(why) => {
            // Why is git's own words, often longer than a row
            for (i, l) in wrap(why, r.width as usize - 2).iter().take(r.height.saturating_sub(2) as usize).enumerate() {
                pen.write(r.x + 1, r.y + 2 + i as u16, r.width - 2, l, style(MARK, BG));
            }
            return;
        }
    };
    for (i, l) in lines.iter().enumerate().skip(c.top).take(v.seen.code_rows) {
        let y = r.y + 1 + (i - c.top) as u16;
        let on = i + 1 == c.line;
        let bg = if on { mix(BG, MARK, 0.18) } else { BG };
        pen.fill(Rect { y, height: 1, ..r }, style(TEXT, bg));
        let number = format!("{:>6} ", i + 1);
        let mut x = r.x + pen.write(r.x, y, 7, &number, style(if on { MARK } else { mix(MUTE, BG, 0.35) }, bg));
        // A line too long for the pane ends in …
        for (s, color) in code::colors(&trim(l, r.right().saturating_sub(x) as usize)) {
            let room = r.right().saturating_sub(x);
            x += pen.write(x, y, room, &s, style(color, bg));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::tests::{press, serial, view};
    use crate::talk::Talk;
    use crate::view::{CodeView, tests::said};

    fn screen(v: &mut View, w: u16, h: u16) -> Buffer {
        let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
        draw(&mut Pen { buf: &mut buf, plain: false }, &["一枚目".into(), "二枚目".into()], 0, v, None);
        buf
    }

    fn text(b: &Buffer) -> String {
        let w = b.area().width as usize;
        b.content().chunks(w).map(|row| row.iter().map(|c| c.symbol()).collect::<String>() + "\n").collect()
    }

    /// The cell after a full-width character is left empty, and full-width characters don't stick out past the right edge.
    fn whole(b: &Buffer) {
        for row in b.content().chunks(b.area().width as usize) {
            for (x, c) in row.iter().enumerate() {
                if c.symbol().chars().next().is_some_and(|ch| wide(ch) == 2) {
                    assert_eq!(row.get(x + 1).map(|n| n.symbol()), Some(" "), "{}", c.symbol());
                }
            }
        }
    }

    #[test]
    fn moving_far_away_still_shows_the_diagram() {
        for mut v in [view(), serial(60)] {
            screen(&mut v, 120, 30);
            for far in [(0.0, 1000.0), (1000.0, 0.0), (-1000.0, -1000.0)] {
                let cam = v.cam.unwrap();
                (v.free, v.cam) = (true, Some((cam.0 + far.0, cam.1 + far.1)));
                let b = screen(&mut v, 120, 30);
                let m = v.seen.map;
                let seen = (m.top()..m.bottom()).flat_map(|y| (m.left()..m.right()).map(move |x| (x, y))).filter(|&p| b[p].symbol() != " ").count();
                assert!(seen > 20, "{far:?}\n{}", text(&b));
            }
        }
    }

    #[test]
    fn the_kept_participants_are_not_shown_twice() {
        let mut v = serial(60);
        // Count only inside the diagram (the names also show in the right panel)
        let names = |b: &Buffer, m: Rect| b.content().chunks(120).map(|r| r[..m.right() as usize].iter().map(|c| c.symbol()).collect::<String>()).filter(|r| r.contains("AAA")).count();
        let b = screen(&mut v, 120, 30);
        assert_eq!(names(&b, v.seen.map), 1);
        // Even after dragging or zooming past the diagram's top edge
        let cam = v.cam.unwrap();
        (v.free, v.cam) = (true, Some((cam.0, cam.1 - 20.0)));
        v.aim = v.cam.unwrap();
        let b = screen(&mut v, 120, 30);
        assert_eq!(names(&b, v.seen.map), 1);
    }

    #[test]
    fn every_state_is_drawn_at_every_size() {
        let mut long = view();
        long.talk.push(said(Place::Node(1), None, &"長い問い".repeat(20), &"長い答え。".repeat(80)));
        for i in 0..6 {
            long.talk.push(said(Place::Node(1), Some((i, 0)), "深い枝", "答え。"));
        }
        long.talk.push(Talk::new(Place::Edge(0), None, None, "待っている".into()));
        press(&mut long, "→t");
        let mut code = view();
        code.d.sources.insert(0, vec![crate::svg::Source { path: "a/b.rs".into(), line: 3, label: "根拠".into() }]);
        code.code = Some(CodeView { source: 0, lines: Ok(vec!["let 変数 = \"全角\"; // x".repeat(9); 40]), line: 3, top: 0, g: false, now: false });
        let mut pointed = serial(3);
        pointed.point(crate::view::Target::Edge(1), &"長いメモ".repeat(40)).unwrap();
        for mut v in [view(), serial(3), serial(60), long, code, pointed] {
            for k in ["", "t", "↓", "\n", "x", "\x1b", "\x1b", "]", "h", "\x1b", "n", "n", "u", "r", "→", "v", "f", "f", "+", "+", "+", "-", "/", "長", "\x1b", "?", "質", "\x1b", " "] {
                press(&mut v, k);
                for (w, h) in [(50, 14), (61, 17), (80, 24), (112, 30), (170, 50), (300, 82), (20, 5), (1, 1)] {
                    whole(&screen(&mut v, w, h));
                    v.tick(0.03);
                }
            }
        }
    }

    #[test]
    fn a_small_diagram_is_all_there_with_its_names() {
        let mut v = view();
        let s = text(&screen(&mut v, 170, 40));
        for part in ["待 ち 受 け", "B", "と て も 長 い 名 前 の ", "頼 む", "一 枚 目"] {
            assert!(s.contains(part), "{part}\n{s}");
        }
        assert!(v.seen.mini.is_none());
    }

    #[test]
    fn the_open_diagrams_name_is_seen_among_many() {
        let titles: Vec<String> = (0..12).map(|i| format!("図 number {i} with a long name")).collect();
        for w in [50, 90, 150] {
            for at in 0..12 {
                let mut buf = Buffer::empty(Rect::new(0, 0, w, 30));
                draw(&mut Pen { buf: &mut buf, plain: false }, &titles, at, &mut view(), None);
                let top = text(&buf).lines().next().unwrap().to_string();
                assert!(top.contains(&format!("number {at} with")) && top.contains(&format!("{}/12", at + 1)), "{w} {at} {top}");
                assert!(top.contains('+'), "shows that some diagrams don't fit: {w} {at} {top}");
            }
        }
        // If they fit, no name is cut
        let two = ["issue #225：look が画面ストリームでも効く".to_string(), "issue #225：PNG の look で tap がずれる".to_string()];
        let mut buf = Buffer::empty(Rect::new(0, 0, 120, 30));
        draw(&mut Pen { buf: &mut buf, plain: false }, &two, 1, &mut view(), None);
        let top = text(&buf).lines().next().unwrap().replace(' ', "");
        assert!(top.contains("画面ストリームでも効く") && top.contains("tapがずれる") && !top.contains('…') && !top.contains('+'), "{top}");
    }

    #[test]
    fn the_cursor_waits_where_the_question_is_typed() {
        let mut v = view();
        screen(&mut v, 120, 30);
        assert_eq!(v.seen.caret, None);
        press(&mut v, "?");
        v.paste("あいう");
        let b = screen(&mut v, 120, 30);
        let (x, y) = v.seen.caret.unwrap();
        assert_eq!(b[(x, y)].symbol(), "▏");
        assert_eq!(b[(x - 2, y)].symbol(), "う");
        press(&mut v, "\x1b");
        screen(&mut v, 120, 30);
        assert_eq!(v.seen.caret, None);
    }

    #[test]
    fn the_state_is_always_on_the_screen() {
        for mut v in [view(), serial(3), serial(60)] {
            for k in ["", " ", "→", "u", "n", "r", "\x1b"] {
                press(&mut v, k);
                for (w, h) in [(50, 14), (80, 24), (170, 50)] {
                    let s = text(&screen(&mut v, w, h)).replace(' ', "");
                    let (what, how) = v.state();
                    assert!(s.contains(&what) && s.contains(&how.replace(' ', "")), "{k} {w} {what}\n{s}");
                }
            }
        }
        // The longest state on the narrowest screen: the state is cut, not how to leave it (English is longer still)
        let mut v = view();
        v.talk.push(said(Place::Node(0), None, "箱", "とても長い名前の、箱に入らない箱 に書く。"));
        v.point(crate::view::Target::Node(0), "").unwrap();
        press(&mut v, "af");
        let s = text(&screen(&mut v, 50, 14)).replace(' ', "");
        let (what, how) = v.state();
        let line = s.lines().find(|l| l.contains("エージェントが指した")).unwrap_or("");
        assert!(what.contains("全体表示") && how == "esc で戻す" && line.contains("escで戻す"), "{what}\n{s}");
    }

    #[test]
    fn a_sequence_looking_at_a_box_keeps_its_lines_flowing() {
        let mut v = serial(3);
        press(&mut v, "→");
        assert!(v.play && v.mode != Mode::Play, "{:?}", v.mode);
        let one = screen(&mut v, 140, 40);
        v.tick(0.2);
        assert_ne!(screen(&mut v, 140, 40), one);
    }

    #[test]
    fn it_moves_and_stops() {
        let mut v = view();
        let one = screen(&mut v, 140, 40);
        v.tick(0.2);
        assert_ne!(screen(&mut v, 140, 40), one);
        press(&mut v, " ");
        let one = screen(&mut v, 140, 40);
        v.tick(0.2);
        assert_eq!(screen(&mut v, 140, 40), one);
    }

    #[test]
    fn a_tall_sequence_keeps_its_names_and_shows_the_step() {
        let mut v = serial(60);
        for _ in 0..50 {
            press(&mut v, "↓");
        }
        screen(&mut v, 150, 30);
        for _ in 0..100 {
            v.tick(0.05); // moves until it arrives
        }
        let s = text(&screen(&mut v, 150, 30));
        assert!(s.contains("AAA") && s.contains("L50") && s.contains("► 51 L50"), "{s}");
        let mut v = view();
        press(&mut v, "++++++");
        screen(&mut v, 150, 30);
        assert!(v.seen.mini.is_some());
    }

    #[test]
    fn a_click_chooses_the_box_there() {
        let mut v = view();
        screen(&mut v, 140, 40);
        let (&_, &owner) = v.seen.hits.iter().find(|(_, o)| **o == Owner::Node(2)).unwrap();
        v.select(owner);
        assert_eq!((v.at, v.mode.clone()), (2, Mode::Near));
        screen(&mut v, 140, 40);
        assert!(v.seen.hits.values().any(|o| *o == Owner::Edge(1)));
    }

    #[test]
    fn a_long_talk_can_be_read_from_its_beginning() {
        let mut v = view();
        v.talk.push(said(Place::Whole, None, "問", &(0..60).map(|i| format!("行{i}x\n")).collect::<String>()));
        let mut seen = String::new();
        for _ in 0..40 {
            seen += &text(&screen(&mut v, 120, 30));
            v.scroll += 3;
        }
        for i in 0..60 {
            assert!(seen.contains(&format!("行 {i}x")), "{i}");
        }
    }

    #[test]
    fn a_place_that_was_asked_about_is_marked_and_shows_its_talk() {
        let mut v = view();
        v.talk.push(said(Place::Node(0), None, "なぜ", "それは一つめ。二つめの文。"));
        v.talk.push(said(Place::Node(0), Some((0, 1)), "枝の問い", "枝の答え。"));
        v.talk.push(Talk::new(Place::Edge(0), None, None, "待ち".into()));
        let s = text(&screen(&mut v, 150, 40));
        assert!(s.contains("?2") && s.contains("?.") && s.contains("ほ か の 場 所 に 質 問  3 件") && !s.contains("な ぜ"), "{s}");
        press(&mut v, "]");
        let s = text(&screen(&mut v, 150, 40));
        assert!(s.contains("? な ぜ") && s.contains("└ 二 つ め の 文 。") && s.contains("  ? 枝 の 問 い"), "{s}");
        assert!(v.seen.lines.values().any(|&i| i == (0, 2)) && v.seen.lines.values().any(|&i| i == (1, 1)));
        press(&mut v, "t");
        let b = screen(&mut v, 150, 40);
        let y = v.seen.lines.iter().filter(|l| Some(*l.1) == v.focus).map(|l| *l.0).min().unwrap();
        assert_eq!(b[(148, y)].style().bg, Some(rgb(mix(BG, MARK, 0.28))), "the picked sentence is colored across whole rows");
    }

    #[test]
    fn page_keys_go_the_right_way_over_questions_too() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let page = |v: &mut View, k: KeyCode| v.key(KeyEvent::new(k, KeyModifiers::NONE));
        let mut v = view();
        v.talk.push(said(Place::Whole, None, "問", &(0..80).map(|i| format!("行{i}x\n")).collect::<String>()));
        assert!(text(&screen(&mut v, 140, 30)).contains("行 79x"), "starts at the end");
        page(&mut v, KeyCode::PageUp);
        assert!(!text(&screen(&mut v, 140, 30)).contains("行 79x"), "up, away from the end");
        page(&mut v, KeyCode::PageDown);
        assert!(text(&screen(&mut v, 140, 30)).contains("行 79x"), "down, back to it");
        // Without questions, down is down
        let mut w = view();
        page(&mut w, KeyCode::PageDown);
        assert_eq!(w.scroll, 8);
    }

    #[test]
    fn the_sentence_chosen_is_always_in_sight() {
        let mut v = view();
        v.talk.push(said(Place::Whole, None, "問", &(0..80).map(|i| format!("文{i}です。")).collect::<String>()));
        press(&mut v, "t");
        for _ in 0..90 {
            for (w, h) in [(150, 30), (80, 20)] {
                screen(&mut v, w, h);
                assert!(v.seen.lines.values().any(|&i| Some(i) == v.focus), "{:?}", v.focus);
            }
            press(&mut v, "↓");
        }
    }

    #[test]
    fn the_draft_is_shown_and_scrolls() {
        let mut v = view();
        let mut f = Finish::ready(&(0..90).map(|i| format!("- 行{i}x\n")).collect::<String>());
        for (w, h) in [(50, 14), (120, 40)] {
            for at in [0, 30, 900] {
                f.scroll = at;
                let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
                draw(&mut Pen { buf: &mut buf, plain: false }, &["x".into()], 0, &mut v, Some(&mut f));
                let s = text(&buf);
                assert!(s.contains(if at == 0 { "行 0x" } else if at == 30 { "行 30x" } else { "行 89x" }), "{w} {at}\n{s}");
            }
        }
    }

    #[test]
    fn a_box_that_cites_no_code_says_so_only_in_a_diagram_about_code() {
        let mut v = view();
        v.mode = Mode::Near; // sources aren't listed while it plays
        assert!(!text(&screen(&mut v, 120, 30)).contains("根 拠 な し"));
        v.d.rev = Some("r".into());
        let s = text(&screen(&mut v, 120, 30));
        assert!(s.contains("根 拠 な し"), "{s}");
        v.d.sources.insert(0, vec![crate::svg::Source { path: "a.rs".into(), line: 1, label: "x".into() }]);
        assert!(!text(&screen(&mut v, 120, 30)).contains("根 拠 な し"), "box 0 cites code");
    }

    #[test]
    fn a_diagram_of_a_pull_request_colors_what_changed_and_says_what_the_marks_mean() {
        let mut v = view();
        let s = text(&screen(&mut v, 170, 40)).replace(' ', "");
        assert!(!s.contains("追加") && !s.contains('['), "no marks: no legend\n{s}");
        let lit: Option<Lit> = None;
        let fg = |v: &View, owner, part| paint(v, &Cell { ink: Ink::Ch('x'), owner, part }, &lit, None, v.d.marked()).0;
        assert_eq!((fg(&v, Owner::Node(2), Part::Border), fg(&v, Owner::Edge(0), Part::Wire)), (hue("backend"), LINE));
        let mut v = view();
        (v.d.nodes[0].change, v.d.nodes[1].change, v.d.edges[0].change, v.d.edges[1].change) = (Some(Change::Removed), Some(Change::Modified), Some(Change::Added), Some(Change::Removed));
        let s = text(&screen(&mut v, 170, 40)).replace(' ', "");
        assert!(s.contains("[−]") && s.contains("[~]") && s.contains("+頼む") && s.contains("+追加~変更−削除"), "{s}");
        // Color means change: what was done, and none for what was left as it was (box c is a backend, line ba a plain one)
        assert_eq!([fg(&v, Owner::Node(0), Part::Mark), fg(&v, Owner::Node(0), Part::Border), fg(&v, Owner::Node(1), Part::Mark)], [hue("security"), hue("security"), hue("cloud")]);
        assert_eq!([fg(&v, Owner::Node(2), Part::Border), fg(&v, Owner::Edge(0), Part::Wire), fg(&v, Owner::Edge(1), Part::Head), fg(&v, Owner::Edge(2), Part::Wire)], [hue(""), hue("backend"), hue("security"), LINE]);
        // A terminal that gets ASCII gets its minus too
        let mut buf = Buffer::empty(Rect::new(0, 0, 170, 40));
        draw(&mut Pen { buf: &mut buf, plain: true }, &["x".into()], 0, &mut v, None);
        let s = text(&buf).replace(' ', "");
        assert!(s.contains("[-]") && s.contains("-削除") && !s.contains('−'), "{s}");
        // The removed box's code is at the merge-base, and its pane says so
        (v.d.rev, v.d.base) = (Some("aaaaaaaa1".into()), Some("bbbbbbbb2".into()));
        for n in [0, 1] {
            v.d.sources.insert(n, vec![crate::svg::Source { path: "a/b.rs".into(), line: 3, label: String::new() }]);
        }
        v.code = Some(CodeView { source: 0, lines: Ok(vec!["x".into(); 9]), line: 3, top: 0, g: false, now: false });
        assert!(text(&screen(&mut v, 140, 30)).contains(" a/b.rs:3  bbbbbbbb "));
        v.at = 1;
        assert!(text(&screen(&mut v, 140, 30)).contains(" a/b.rs:3  aaaaaaaa "));
    }

    #[test]
    fn a_source_whose_file_changed_since_the_diagram_says_so() {
        let mut v = view();
        v.mode = Mode::Near;
        v.d.sources.insert(0, vec![crate::svg::Source { path: "a/b.rs".into(), line: 3, label: "根拠".into() }]);
        v.code = Some(CodeView { source: 0, lines: Ok(vec!["x".into(); 9]), line: 3, top: 0, g: false, now: false });
        assert!(!text(&screen(&mut v, 140, 30)).contains("変 わ"));
        v.changed.insert("a/b.rs".into());
        let s = text(&screen(&mut v, 140, 30));
        assert!(s.contains("b.rs:3 図 の あ と で 変 更") && s.contains("今 の フ ァ イ ル は 変 わ っ て い る"), "{s}");
    }

    #[test]
    fn the_code_pane_says_which_version_it_shows_and_what_w_and_esc_do() {
        let mut v = view();
        v.d.sources.insert(0, vec![crate::svg::Source { path: "a/b.rs".into(), line: 3, label: "根拠".into() }]);
        v.code = Some(CodeView { source: 0, lines: Ok(vec!["x".into(); 9]), line: 3, top: 0, g: false, now: false });
        let s = text(&screen(&mut v, 140, 30));
        assert!(!s.contains("w 今") && s.contains("esc 図 へ 戻 る"), "w only when the file changed: {s}");
        v.changed.insert("a/b.rs".into());
        assert!(text(&screen(&mut v, 140, 30)).contains("w 今 の フ ァ イ ル"));
        v.code.as_mut().unwrap().now = true;
        let s = text(&screen(&mut v, 140, 30));
        assert!(s.contains("a/b.rs:3  今 の フ ァ イ ル （ 行 は ず れ て い る か も し れ な い ）") && s.contains("esc 図 の 版 へ") && !s.contains("w 今"), "{s}");
    }

    #[test]
    fn what_a_cited_line_says_is_shown_under_it() {
        let mut v = view();
        v.mode = Mode::Near;
        v.d.sources.insert(0, vec![crate::svg::Source { path: "a/b.rs".into(), line: 3, label: "根拠".into() }, crate::svg::Source { path: "a/b.rs".into(), line: 4, label: String::new() }]);
        assert!(!text(&screen(&mut v, 140, 30)).contains("空 行"), "nothing until it is read");
        v.cited.insert((0, 0), Some("fn handle() {".into()));
        v.cited.insert((0, 1), Some(String::new()));
        let s = text(&screen(&mut v, 140, 30));
        assert!(s.contains("    fn handle() {") && s.contains("（ 空 行 ）"), "{s}");
    }

    #[test]
    fn code_shows_its_line_and_why_there_is_none() {
        let mut v = view();
        v.d.sources.insert(0, vec![crate::svg::Source { path: "a/b.rs".into(), line: 3, label: "根拠".into() }]);
        v.code = Some(CodeView { source: 0, lines: Ok((1..9).map(|i| format!("line{i}")).collect()), line: 3, top: 0, g: false, now: false });
        let s = text(&screen(&mut v, 120, 30));
        assert!(s.contains("a/b.rs:3") && s.contains("     3 line3") && s.contains("line8"), "{s}");
        v.code.as_mut().unwrap().lines = Err("ないものはない".into());
        assert!(text(&screen(&mut v, 120, 30)).contains("な い も の"));
    }

    #[test]
    fn why_code_cant_be_read_is_shown_whole() {
        let mut v = view();
        v.d.sources.insert(0, vec![crate::svg::Source { path: "src/components/settings/Panel.tsx".into(), line: 1, label: String::new() }]);
        let why = "0123abcd で読めない：fatal: path 'src/components/settings/Panel.tsx' exists on disk, but not in '0123abcd'";
        v.code = Some(CodeView { source: 0, lines: Err(why.into()), line: 1, top: 0, g: false, now: false });
        let s = text(&screen(&mut v, 80, 24)).replace([' ', '\n'], "");
        assert!(s.contains(&why.replace(' ', "")), "{s}");
    }

    #[test]
    fn what_waits_keeps_moving_while_the_diagram_holds_still() {
        // A paused step, a box looked at while a sequence plays, a paused diagram
        for (mut v, keys) in [(serial(3), "↓"), (serial(3), "→"), (view(), " ")] {
            press(&mut v, keys);
            let mut t = Talk::new(v.place(), None, None, "q".into());
            t.asking = Some(crate::ask::never());
            v.talk.push(t);
            let mut seen = std::collections::BTreeSet::new();
            for _ in 0..30 {
                v.tick(0.1);
                let s = text(&screen(&mut v, 130, 24));
                let dots = |s: &str| s.trim_start().chars().take_while(|&c| c == '.').count();
                let thinking = s.split("考 え て い ま す").nth(1).map(dots);
                let mark = (v.place() != Place::Whole).then(|| s.split('?').filter(|p| p.starts_with('.')).map(dots).next());
                seen.insert((thinking, mark));
            }
            let (dots, marks): (std::collections::BTreeSet<_>, std::collections::BTreeSet<_>) = seen.iter().cloned().unzip();
            assert!(dots.len() > 1 && (marks == [None].into() || marks.len() > 1), "{keys}: {seen:?}");
        }
    }

    #[test]
    fn with_code_open_the_panel_is_about_its_box() {
        let mut v = view();
        v.d.sources.insert(1, vec![crate::svg::Source { path: "a/b.rs".into(), line: 3, label: "根拠".into() }]);
        v.talk.push(said(Place::Edge(0), None, "線の問", "線の答え。"));
        v.talk.push(said(Place::Node(1), None, "箱の問", "箱の答え。"));
        press(&mut v, "no");
        v.code.as_mut().unwrap().lines = Ok(vec!["x".into(); 9]);
        let s = text(&screen(&mut v, 120, 36)).replace(' ', "");
        assert!(s.contains("?箱の問") && !s.contains("線の問") && !s.contains("1/3") && s.contains("►b.rs:3"), "{s}");
    }

    #[test]
    fn where_the_agent_pointed_is_on_the_screen() {
        let mut v = view();
        v.d.sources.insert(1, vec![crate::svg::Source { path: "a/b.rs".into(), line: 3, label: "根拠".into() }]);
        v.talk.push(Talk { chat: true, ..said(Place::Node(1), None, "会話の問", "会話の答え。") });
        v.point(crate::view::Target::Node(1), "ここで受け取る").unwrap();
        let s = text(&screen(&mut v, 120, 36)).replace(' ', "");
        for part in ["エージェントが指した", "escで元の所へ", "ここで受け取る", "?会話の問", "会話から", "会話の答え。"] {
            assert!(s.contains(part), "{part}\n{s}");
        }
        // With the code open there's no state row on top, but the right panel and the keys below tell
        v.point(crate::view::Target::Code(1, 0), "").unwrap();
        let s = text(&screen(&mut v, 120, 36)).replace(' ', "");
        assert!(s.contains("a/b.rs:3") && s.contains("エージェントが指した") && s.contains("esc元の所へ") && !s.contains("図へ戻る"), "{s}");
        press(&mut v, "\x1b");
        let s = text(&screen(&mut v, 120, 36)).replace(' ', "");
        assert!(!s.contains("エージェントが指した") && !s.contains("ここで受け取る"), "{s}");
    }

    #[test]
    fn a_question_for_the_conversation_says_where_it_goes_and_waits_there() {
        let mut v = view();
        v.typing = Some((crate::view::deep(), String::new()));
        assert!(text(&screen(&mut v, 120, 36)).replace(' ', "").contains("tabふつうに"));
        v.route = Some("relay.sock".into());
        let s = text(&screen(&mut v, 120, 36)).replace(' ', "");
        assert!(s.contains("tab隣の会話"), "{s}");
        v.typing = Some((crate::view::chat(), "なに".into()));
        let s = text(&screen(&mut v, 120, 36)).replace(' ', "");
        assert!(s.contains("会なに") && s.contains("enter隣の会話に送る"), "{s}");
        v.typing = None;
        v.talk.push(Talk { chat: true, sent: Some("1".into()), ..Talk::new(Place::Whole, None, None, "待つ問".into()) });
        let s = text(&screen(&mut v, 120, 36)).replace(' ', "");
        for part in ["?待つ問", "会話から", "会話で答えを待っている"] {
            assert!(s.contains(part), "{part}\n{s}");
        }
        assert!(!s.contains("考えています"), "{s}");
    }

    fn footer(b: &Buffer) -> String {
        text(b).lines().last().unwrap().replace(' ', "")
    }

    #[test]
    fn the_keys_below_are_the_ones_that_work_now() {
        let one = |v: &mut View| {
            let mut buf = Buffer::empty(Rect::new(0, 0, 120, 30));
            draw(&mut Pen { buf: &mut buf, plain: false }, &["x".into()], 0, v, None);
            buf
        };
        let mut v = view();
        press(&mut v, "?");
        let f = footer(&one(&mut v));
        assert!(f.contains("enter送る") && f.contains("tab聞き方を変える") && f.contains("escやめる") && !f.contains("次の質問"), "{f}");
        press(&mut v, "\x1b/");
        let f = footer(&one(&mut v));
        assert!(f.contains("enter探す") && !f.contains("tab"), "{f}");
        // The summary: enter and e only once the draft is there
        let mut f = Finish::ready("x");
        f.done = false;
        let mut buf = Buffer::empty(Rect::new(0, 0, 120, 30));
        draw(&mut Pen { buf: &mut buf, plain: false }, &["x".into()], 0, &mut view(), Some(&mut f));
        let keys = footer(&buf);
        assert!(!keys.contains("これで終わる") && !keys.contains("エディタ") && keys.contains("まとめずに終わる"), "{keys}");
        // One that couldn't be made: no enter (it would replace the checked summary), but e to write one
        let mut f = Finish::unmade();
        draw(&mut Pen { buf: &mut buf, plain: false }, &["x".into()], 0, &mut view(), Some(&mut f));
        let (keys, all) = (footer(&buf), text(&buf).replace(' ', ""));
        assert!(!keys.contains("これで終わる") && keys.contains("エディタ") && all.contains("下書きを作れなかった") && !all.contains("enterで終わる"), "{keys}");
        // When finishing also tells the conversation, enter says so before it is pressed
        let mut f = Finish::ready("x");
        draw(&mut Pen { buf: &mut buf, plain: false }, &["x".into()], 0, &mut view(), Some(&mut f));
        assert!(footer(&buf).contains("enterこれで終わる"), "{}", footer(&buf));
        f.tells = true;
        let mut buf = Buffer::empty(Rect::new(0, 0, 140, 30));
        draw(&mut Pen { buf: &mut buf, plain: false }, &["x".into()], 0, &mut view(), Some(&mut f));
        assert!(footer(&buf).contains("enter終わって、会話にまとめの場所を知らせる"), "{}", footer(&buf));
        // A sentence picked and the boxes its answer names lit: esc puts them out first
        let mut v = view();
        v.talk.push(said(Place::Node(0), None, "箱", "とても長い名前の、箱に入らない箱 に書く。"));
        press(&mut v, "]t");
        assert!(footer(&one(&mut v)).contains("esc図へ戻る"));
        press(&mut v, "a");
        assert!(footer(&one(&mut v)).contains("esc戻す"));
    }

    #[test]
    fn a_mark_on_the_right_half_of_a_full_width_letter_keeps_its_question_mark() {
        use crate::svg::tests::{page, wire};
        // One-row boxes: the mark goes on the row of the name
        let bar = |id: &str, x: i32, label: &str| format!(r#"<g data-node-id="{id}" data-node-label="{label}" data-node-kind="backend"><rect x="{x}" y="40" width="161" height="14" class="c-backend"/><text data-node-label="" x="{}" y="47" text-anchor="middle">{label}</text></g>"#, x + 80);
        let d = crate::svg::read(&page(900, 300, &(wire("ab", "a", "b", "200,70;600,70", "x") + &bar("a", 40, "あいうえおかきくけこさしすせそ") + &bar("b", 600, "たちつてとなにぬねの")))).unwrap();
        let mut v = View::new(d, "/x.html".into(), None);
        v.talk.extend([said(Place::Node(0), None, "q", "a。"), said(Place::Node(1), None, "q", "a。")]);
        let mut buf = Buffer::empty(Rect::new(0, 0, 170, 50));
        for _ in 0..4 {
            draw(&mut Pen { buf: &mut buf, plain: false }, &["x".into()], 0, &mut v, None);
            v.tick(0.5);
        }
        whole(&buf);
        assert!(text(&buf).matches("?1").count() == 2, "{}", text(&buf));
    }

    #[test]
    fn what_doesnt_fit_ends_in_an_ellipsis() {
        // The key help
        let mut v = view();
        press(&mut v, "h");
        let s = text(&screen(&mut v, 50, 30));
        assert!(s.lines().any(|l| l.contains("い ま 見 て い る") && l.contains('…')), "{s}");
        // A line of code
        let mut v = view();
        v.d.sources.insert(0, vec![crate::svg::Source { path: "a.rs".into(), line: 1, label: String::new() }]);
        v.code = Some(CodeView { source: 0, lines: Ok(vec![format!("{}終わり", "x".repeat(300))]), line: 1, top: 0, g: false, now: false });
        let s = text(&screen(&mut v, 120, 30));
        assert!(s.lines().any(|l| l.contains("     1 xxx") && l.contains('…')), "{s}");
        // A question taller than the panel
        let mut v = view();
        press(&mut v, "?");
        v.paste(&"長い質問".repeat(60));
        let b = screen(&mut v, 80, 24);
        let (x, y) = (v.seen.panel.x + 2, v.seen.panel.y + 1);
        assert_eq!(b[(x, y)].symbol(), "…", "{}", text(&b));
        // The summary's title in a narrow pane
        let mut buf = Buffer::empty(Rect::new(0, 0, 30, 10));
        finish_pane(&mut Pen { buf: &mut buf, plain: false }, Rect::new(0, 0, 30, 10), &mut Finish::ready("x"));
        assert!(text(&buf).lines().nth(1).unwrap().contains('…'), "{}", text(&buf));
        // A long name of the open diagram leaves room for how many more there are
        let titles = vec!["とても長い図の名前".repeat(6), "二枚目".into(), "三枚目".into()];
        let mut buf = Buffer::empty(Rect::new(0, 0, 100, 35));
        draw(&mut Pen { buf: &mut buf, plain: false }, &titles, 0, &mut view(), None);
        assert!(text(&buf).lines().next().unwrap().contains("+2"), "{}", text(&buf));
    }

    #[test]
    fn plain_terminals_get_no_arrows_or_heavy_bars_either() {
        let mut v = serial(6);
        // An activation bar on a lifeline
        v.d.bars.push([150.0, 100.0, 10.0, 200.0]);
        press(&mut v, "↓↓");
        v.talk.push(said(Place::Edge(2), None, "問", "答え。"));
        press(&mut v, "t");
        let draw_in = |v: &mut View, plain: bool| {
            let mut buf = Buffer::empty(Rect::new(0, 0, 140, 40));
            draw(&mut Pen { buf: &mut buf, plain }, &["x".into()], 0, v, None);
            text(&buf)
        };
        let fancy = draw_in(&mut v, false);
        assert!(['┃', '↑', '↓'].iter().all(|&c| fancy.contains(c)), "{fancy}");
        let plain = draw_in(&mut v, true);
        assert!(!plain.contains(['┃', '↑', '↓', '»']), "{plain}");
        // » is the deep mark in English
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 1));
        let mut pen = Pen { buf: &mut buf, plain: true };
        for (x, c) in "┃↑↓»".chars().enumerate() {
            pen.put(x as u16, 0, c, Style::default());
        }
        assert_eq!(text(&buf), "|^v>\n");
    }

    #[test]
    fn plain_terminals_get_no_box_drawing() {
        let mut v = view();
        let mut buf = Buffer::empty(Rect::new(0, 0, 140, 40));
        draw(&mut Pen { buf: &mut buf, plain: true }, &["x".into()], 0, &mut v, None);
        let s = text(&buf);
        assert!(!s.chars().any(|c| PLAIN.iter().any(|p| p.0 == c)), "{s}");
    }
}
