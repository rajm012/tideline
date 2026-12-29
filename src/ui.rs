//! What the dashboard and the floating widget look like.
//!
//! The dashboard is a cross-section of the sea at the waterline: downloads rise
//! above it, uploads hang below it, and what has accumulated lies in the deep.
use crate::paint::{Align::*, Canvas, Face::*, Rect, Rgba};
use crate::{dates, probe::Info, store};
use std::collections::{BTreeMap, VecDeque};

pub const MAIN: (f32, f32) = (400.0, 756.0);
pub const WIDGET: (f32, f32) = (236.0, 48.0);
pub const SAMPLES: usize = 92;
pub const TITLE_H: f32 = 44.0;

const L: f32 = 24.0;
const R: f32 = MAIN.0 - 24.0;
const WATER: f32 = 306.0;
const CREST: f32 = 138.0;
const TROUGH: f32 = 62.0;

pub struct Theme {
    sky: (Rgba, Rgba),
    water: (Rgba, Rgba),
    ink: Rgba,
    soft: Rgba,
    hair: Rgba,
    line: Rgba,
    pub down: Rgba,
    pub up: Rgba,
    knob: Rgba,
}

const fn c(v: u32) -> Rgba {
    Rgba(v, 1.0)
}

pub const DARK: Theme = Theme {
    sky: (c(0x20373F), c(0x182C35)),
    water: (c(0x13242C), c(0x0C1920)),
    ink: c(0xEAF3F5),
    soft: c(0xA3B9C0),
    hair: Rgba(0xCFE6EC, 0.13),
    line: Rgba(0xDDF0F4, 0.55),
    down: c(0x2F9FC4),
    up: c(0xE0764A),
    knob: c(0xF4FAFB),
};

pub const LIGHT: Theme = Theme {
    sky: (c(0xFAFCFC), c(0xEAF2F4)),
    water: (c(0xDFEBEE), c(0xD0E0E5)),
    ink: c(0x10242C),
    soft: c(0x46606A),
    hair: Rgba(0x10343F, 0.13),
    line: Rgba(0x10343F, 0.50),
    down: c(0x0F7FA6),
    up: c(0xD0592B),
    knob: c(0xFFFFFF),
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Button {
    Widget,
    Minimise,
    Close,
    Autostart,
    Units,
}

pub const BUTTONS: [(Button, Rect); 5] = [
    (Button::Widget, Rect::new(268.0, 6.0, 40.0, 32.0)),
    (Button::Minimise, Rect::new(310.0, 6.0, 40.0, 32.0)),
    (Button::Close, Rect::new(352.0, 6.0, 40.0, 32.0)),
    (Button::Autostart, Rect::new(16.0, 712.0, 172.0, 32.0)),
    (Button::Units, Rect::new(268.0, 712.0, 116.0, 32.0)),
];

pub struct View<'a> {
    pub theme: &'a Theme,
    pub history: &'a VecDeque<(f32, f32)>,
    /// How far we are between the last sample and the next, 0..1.
    pub phase: f32,
    /// Pixels per square root of bytes/s, eased between frames by the caller.
    pub zoom: f32,
    pub now: (f64, f64),
    pub peak: f64,
    pub bits: bool,
    pub autostart: bool,
    pub widget: bool,
    pub info: &'a Info,
    pub adapter: &'a str,
    pub ip: &'a str,
    pub link_bps: u64,
    pub days: &'a BTreeMap<i32, store::Bytes>,
    pub today: i32,
    pub day: store::Bytes,
    pub month: store::Bytes,
    pub total: store::Bytes,
    pub mouse: Option<(f32, f32)>,
    pub focus: Option<Button>,
}

/// Square-root height scale: it keeps a 50 KB/s trickle visible next to a
/// 10 MB/s download. Both directions share it, so heights stay comparable.
pub fn target_zoom(history: &VecDeque<(f32, f32)>) -> f32 {
    let (d, u) = history.iter().fold((60e3f32, 12e3f32), |m, h| (m.0.max(h.0), m.1.max(h.1)));
    (CREST / d.sqrt()).min(TROUGH / u.sqrt())
}

fn size_text(b: u64) -> String {
    let (n, u) = store::size(b);
    format!("{n} {u}")
}

fn speed_text(v: f64, bits: bool) -> String {
    let (n, u) = store::speed(v, bits);
    format!("{n} {u}")
}

fn arrow(g: &Canvas, x: f32, y: f32, s: f32, down: bool, c: Rgba) {
    // A triangle whose vertical middle is y.
    let d = if down { 1.0 } else { -1.0 };
    let h = s * 0.42 * d;
    g.polygon(&[(x, y - h), (x + s, y - h), (x + s / 2.0, y + h)], c);
}

struct Tide {
    left: f32,
    right: f32,
    water: f32,
    zoom: f32,
    phase: f32,
    samples: usize,
}

impl Tide {
    fn step(&self) -> f32 {
        (self.right - self.left) / (self.samples - 3) as f32
    }
    fn x(&self, age: usize) -> f32 {
        self.right + self.step() * (1.0 - self.phase - age as f32)
    }

    fn draw(&self, g: &Canvas, t: &Theme, h: &VecDeque<(f32, f32)>, crest: f32, trough: f32, swell: bool) {
        let n = h.len().min(self.samples);
        let recent: Vec<(f32, f32)> = h.iter().rev().take(n).copied().collect();
        let pts = |pick: fn(&(f32, f32)) -> f32, sign: f32, smooth: usize| -> Vec<(f32, f32)> {
            (0..n)
                .map(|i| {
                    let w = &recent[i..(i + smooth).min(n)];
                    let avg = w.iter().map(pick).sum::<f32>() / w.len() as f32;
                    (self.x(i), self.water - sign * avg.sqrt() * self.zoom)
                })
                .collect()
        };
        if swell {
            // The slower rise and fall behind: a 12-second average.
            g.wave(&pts(|p| p.0, 1.0, 12), self.water, self.water - crest, t.down.alpha(0.10), t.down.alpha(0.30), None);
            g.wave(&pts(|p| p.1, -1.0, 12), self.water, self.water + trough, t.up.alpha(0.10), t.up.alpha(0.26), None);
        }
        g.wave(&pts(|p| p.0, 1.0, 1), self.water, self.water - crest, t.down.alpha(0.12), t.down.alpha(0.62), Some((2.0, t.down)));
        g.wave(&pts(|p| p.1, -1.0, 1), self.water, self.water + trough, t.up.alpha(0.12), t.up.alpha(0.58), Some((2.0, t.up)));
    }
}

/// The largest "round" speed that still fits under the crest.
fn grid_value(top: f64, bits: bool) -> f64 {
    let base = if bits { 125.0 } else { 1024.0 };
    let k: f64 = if bits { 1000.0 } else { 1024.0 };
    let mut best = base;
    for unit in 0..4 {
        for m in [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0] {
            let val = m * base * k.powi(unit);
            if val <= top && val > best {
                best = val;
            }
        }
    }
    best
}

pub fn dashboard(g: &mut Canvas, v: &View) {
    let t = v.theme;
    g.shade(Rect::new(0.0, 0.0, MAIN.0, WATER), t.sky.0, t.sky.1);
    g.shade(Rect::new(0.0, WATER, MAIN.0, MAIN.1 - WATER), t.water.0, t.water.1);

    // Title bar: the network you are on is the title.
    let online = v.info.online;
    let name = if v.info.name.is_empty() { if v.adapter.is_empty() { "Not connected" } else { v.adapter } } else { &v.info.name };
    let name: String = if name.chars().count() > 26 { name.chars().take(25).chain(['…']).collect() } else { name.into() };
    g.text(&name, (L, 31.0), Text, 15.0, 600, Left, t.ink);
    let state = match (v.adapter.is_empty(), online) {
        (true, _) => "No network".into(),
        (_, false) => format!("{}, no internet access", v.adapter),
        _ if v.ip.is_empty() => format!("{}, online", v.adapter),
        _ => format!("{}, online, {}", v.adapter, v.ip),
    };
    g.text(&state, (L, 52.0), Text, 12.0, 400, Left, t.soft);

    // Chart
    let tide = Tide { left: 0.0, right: MAIN.0, water: WATER, zoom: v.zoom, phase: v.phase, samples: SAMPLES };
    let top = ((CREST / v.zoom) as f64).powi(2);
    let mark = grid_value(top * 0.98, v.bits);
    let y = WATER - (mark as f32).sqrt() * v.zoom;
    g.line((0.0, y), (MAIN.0, y), 1.0, t.hair);
    tide.draw(g, t, v.history, CREST, TROUGH, true);
    g.line((0.0, WATER), (MAIN.0, WATER), 1.0, t.line);
    let label = speed_text(mark, v.bits).replacen(".00", "", 1).replacen(".0 ", " ", 1);
    g.round(Rect::new(L - 8.0, y - 9.0, 16.0 + 5.6 * label.chars().count() as f32, 18.0), 9.0, t.sky.1);
    g.text(&label, (L, y + 4.0), Text, 11.0, 400, Left, t.soft);

    let probe = v.mouse.filter(|m| m.1 > WATER - CREST && m.1 < WATER + TROUGH).and_then(|m| {
        let age = (1.0 - v.phase - (m.0 - MAIN.0) / tide.step()).round() as usize;
        v.history.iter().rev().nth(age).map(|h| (age, *h))
    });
    let (mut now, mut when) = (v.now, String::new());
    if let Some((age, (d, u))) = probe {
        let x = tide.x(age);
        g.line((x, WATER - CREST), (x, WATER + TROUGH), 1.0, t.line);
        for (y, col) in [(WATER - d.sqrt() * v.zoom, t.down), (WATER + u.sqrt() * v.zoom, t.up)] {
            g.dot((x, y), 6.0, t.sky.1);
            g.dot((x, y), 4.0, col);
        }
        now = (d as f64, u as f64);
        when = if age <= 1 { ", now".into() } else { format!(", {age} s ago") };
    }

    // The two speeds, either side of the water
    let (n, u) = store::speed(now.0, v.bits);
    arrow(g, L, 85.0, 11.0, true, t.down);
    g.text(&format!("Download{when}"), (L + 18.0, 89.5), Text, 13.0, 400, Left, t.soft);
    let w = g.text(&n, (L - 3.0, 150.0), Figure, 68.0, 300, Left, t.ink);
    g.text(u, (L + w + 4.0, 150.0), Text, 18.0, 400, Left, t.soft);

    let (n, u) = store::speed(now.1, v.bits);
    arrow(g, L, 396.0, 11.0, false, t.up);
    g.text(&format!("Upload{when}"), (L + 18.0, 400.5), Text, 13.0, 400, Left, t.soft);
    let w = g.text(&n, (L - 2.0, 438.0), Figure, 38.0, 300, Left, t.ink);
    g.text(u, (L + w + 3.0, 438.0), Text, 14.0, 400, Left, t.soft);

    // Connection facts, right of the upload figure
    let ping = v.info.ping_ms.map_or("–".into(), |p| if p == 0 { "<1 ms".into() } else { format!("{p} ms") });
    let link = if v.link_bps == 0 || v.link_bps == u64::MAX { "–".into() } else { speed_text(v.link_bps as f64 / 8.0, true) };
    for (i, (label, value)) in [("Ping", ping), ("Link", link), ("Peak down", speed_text(v.peak, v.bits))].iter().enumerate() {
        let y = 396.0 + i as f32 * 21.0;
        g.text(label, (236.0, y), Text, 13.0, 400, Left, t.soft);
        g.text(value, (R, y), Text, 13.0, 600, Right, t.ink);
    }
    if let Some(bars) = v.info.bars {
        // Signal strength, beside the network's name
        for i in 0..5u8 {
            let h = 4.0 + 2.2 * i as f32;
            let col = if i < bars { t.ink } else { t.soft.alpha(0.35) };
            g.round(Rect::new(R - 24.0 + i as f32 * 5.0, 90.0 - h, 3.0, h), 1.0, col);
        }
        g.text("Signal", (R - 32.0, 90.0), Text, 12.0, 400, Right, t.soft);
    }

    // Usage
    g.line((L, 464.0), (R, 464.0), 1.0, t.hair);
    let since = v.days.keys().next().map_or(v.today, |d| *d);
    for (i, (label, b)) in [
        ("Today".to_string(), v.day),
        (dates::month_name(v.today).to_string(), v.month),
        (format!("Total since {}", dates::short(since)), v.total),
    ]
    .iter()
    .enumerate()
    {
        let x = L + i as f32 * 122.0;
        g.text(label, (x, 488.0), Text, 13.0, 400, Left, t.soft);
        let (n, u) = store::size(b.0 + b.1);
        let w = g.text(&n, (x - 1.0, 519.0), Figure, 30.0, 350, Left, t.ink);
        g.text(u, (x + w + 2.0, 519.0), Text, 13.0, 400, Left, t.soft);
        for (k, (val, col)) in [(b.0, t.down), (b.1, t.up)].into_iter().enumerate() {
            let y = 540.0 + k as f32 * 17.0;
            arrow(g, x, y - 4.0, 8.0, k == 0, col);
            g.text(&size_text(val), (x + 13.0, y), Text, 12.0, 400, Left, t.soft);
        }
    }

    // Thirty days of bars, resting on the sea bed
    const BASE: f32 = 696.0;
    const TALL: f32 = 78.0;
    const SLOT: f32 = (R - L + 3.0) / 30.0;
    let first = v.today - 29;
    let max = (first..=v.today).filter_map(|d| v.days.get(&d)).map(|b| b.0 + b.1).max().unwrap_or(0).max(1) as f32;
    let hovered = v
        .mouse
        .filter(|m| m.1 > BASE - TALL - 28.0 && m.1 < BASE + 6.0 && m.0 >= L && m.0 < R + 3.0)
        .map(|m| first + ((m.0 - L) / SLOT) as i32);
    for d in first..=v.today {
        let x = L + (d - first) as f32 * SLOT;
        let b = v.days.get(&d).copied().unwrap_or_default();
        let dim = if hovered.is_some_and(|h| h != d) { 0.45 } else { 1.0 };
        let w = SLOT - 3.0;
        let (hd, hu) = (b.0 as f32 / max * TALL, b.1 as f32 / max * TALL);
        if b.0 + b.1 == 0 {
            g.rect(Rect::new(x, BASE - 1.0, w, 1.0), t.soft.alpha(0.4 * dim));
            continue;
        }
        let stacked = hu >= 1.0;
        let hd = hd.max(1.5);
        let cap = |r: Rect, col: Rgba| g.clip(r, || g.round(Rect::new(r.x, r.y, r.w, r.h + 6.0), r.h.min(3.0), col));
        if stacked {
            g.rect(Rect::new(x, BASE - hd, w, hd), t.down.alpha(dim));
            cap(Rect::new(x, BASE - hd - 1.5 - hu, w, hu), t.up.alpha(dim));
        } else {
            cap(Rect::new(x, BASE - hd, w, hd), t.down.alpha(dim));
        }
    }
    match hovered {
        Some(d) => {
            let b = v.days.get(&d).copied().unwrap_or_default();
            let day = if d == v.today { "Today".into() } else { format!("{} {}", dates::weekday(d), dates::short(d)) };
            g.text(&day, (L, 594.0), Text, 12.0, 600, Left, t.ink);
            let mut x = R;
            for (k, val) in [b.1, b.0].into_iter().enumerate() {
                x -= g.text(&size_text(val), (x, 594.0), Text, 12.0, 400, Right, t.ink) + 13.0;
                arrow(g, x, 590.0, 8.0, k == 1, if k == 1 { t.down } else { t.up });
                x -= 14.0;
            }
        }
        None => {
            g.text("Last 30 days", (L, 594.0), Text, 12.0, 400, Left, t.soft);
            g.text(&format!("Highest {}", size_text(if max > 1.0 { max as u64 } else { 0 })), (R, 594.0), Text, 12.0, 400, Right, t.soft);
        }
    }

    // Controls
    for (b, r) in BUTTONS {
        let hot = v.mouse.is_some_and(|m| r.has(m));
        if hot {
            g.round(r, 7.0, t.ink.alpha(0.09));
        }
        if v.focus == Some(b) {
            g.outline(r, 7.0, 2.0, t.ink);
        }
        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        match b {
            Button::Close => {
                g.line((cx - 5.0, cy - 5.0), (cx + 5.0, cy + 5.0), 1.3, t.ink);
                g.line((cx - 5.0, cy + 5.0), (cx + 5.0, cy - 5.0), 1.3, t.ink);
            }
            Button::Minimise => g.line((cx - 5.5, cy), (cx + 5.5, cy), 1.3, t.ink),
            Button::Widget => {
                // A screen with the small floating window in its corner
                g.outline(Rect::new(cx - 8.0, cy - 6.0, 16.0, 12.0), 2.0, 1.3, t.ink);
                let small = Rect::new(cx - 0.5, cy + 0.5, 6.0, 3.5);
                if v.widget { g.rect(small, t.ink) } else { g.outline(small, 0.0, 1.0, t.ink) }
            }
            Button::Autostart => {
                let track = Rect::new(L, cy - 9.0, 32.0, 18.0);
                g.round(track, 9.0, if v.autostart { t.down } else { t.soft.alpha(0.5) });
                g.dot((if v.autostart { L + 23.0 } else { L + 9.0 }, cy), 6.0, t.knob);
                g.text("Start with Windows", (L + 41.0, cy + 4.5), Text, 12.5, 400, Left, t.ink);
            }
            Button::Units => {
                let on = |yes: bool| if yes { (600, t.ink) } else { (400, t.soft) };
                let (w1, c1) = on(v.bits);
                let (w0, c0) = on(!v.bits);
                let w = g.text("Mbps", (R, cy + 4.5), Text, 12.5, w1, Right, c1);
                g.line((R - w - 9.0, cy - 6.0), (R - w - 9.0, cy + 6.0), 1.0, t.soft.alpha(0.5));
                g.text("MB/s", (R - w - 18.0, cy + 4.5), Text, 12.5, w0, Right, c0);
            }
        }
    }
    if let Some(b) = v.mouse.and_then(button_at) {
        let tip = match b {
            Button::Widget => if v.widget { "Hide floating widget" } else { "Show floating widget" },
            Button::Minimise => "Minimise",
            Button::Close => "Close to tray",
            _ => "",
        };
        g.text(tip, (R, 56.0), Text, 12.0, 400, Right, t.soft);
    }
}

pub fn button_at(p: (f32, f32)) -> Option<Button> {
    BUTTONS.iter().find(|(_, r)| r.has(p)).map(|(b, _)| *b)
}

pub fn widget(g: &mut Canvas, v: &View) {
    let t = v.theme;
    let (w, h) = WIDGET;
    const LINE: f32 = 32.0;
    const EDGE: f32 = 66.0;
    g.shade(Rect::new(0.0, 0.0, w, LINE), t.sky.0, t.sky.1);
    g.shade(Rect::new(0.0, LINE, w, h - LINE), t.water.0, t.water.0);
    let zoom = v.zoom * (24.0f32 / CREST).min(12.0 / TROUGH);
    let tide = Tide { left: 0.0, right: EDGE, water: LINE, zoom, phase: 1.0, samples: 36 };
    g.clip(Rect::new(0.0, 0.0, EDGE, h), || tide.draw(g, t, v.history, 24.0, 12.0, false));
    g.line((0.0, LINE), (w, LINE), 1.0, t.hair);

    for (i, val) in [v.now.0, v.now.1].into_iter().enumerate() {
        let y = 20.0 + i as f32 * 18.0;
        arrow(g, EDGE + 10.0, y - 4.5, 9.0, i == 0, if i == 0 { t.down } else { t.up });
        let (n, u) = store::speed(val, v.bits);
        let nw = g.text(&n, (EDGE + 25.0, y), Figure, 14.5, 400, Left, t.ink);
        g.text(u, (EDGE + 28.0 + nw, y), Text, 11.0, 400, Left, t.soft);
    }
    g.text("Today", (w - 12.0, 19.0), Text, 11.0, 400, Right, t.soft);
    let (n, u) = store::size(v.day.0 + v.day.1);
    let uw = g.text(u, (w - 12.0, 38.0), Text, 11.0, 400, Right, t.soft);
    g.text(&n, (w - 15.0 - uw, 38.0), Figure, 14.5, 400, Right, t.ink);
    g.outline(Rect::new(0.5, 0.5, w - 1.0, h - 1.0), 7.0, 1.0, t.hair);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waves_always_fit() {
        for h in [(0.0, 0.0), (5e3, 100.0), (12e6, 3e5), (1e5, 9e6), (3e8, 3e8)] {
            let z = target_zoom(&VecDeque::from([h]));
            assert!(h.0.sqrt() * z <= CREST + 0.01 && h.1.sqrt() * z <= TROUGH + 0.01);
        }
        assert_eq!(grid_value(3.0 * 1024.0 * 1024.0, false), 2.0 * 1024.0 * 1024.0);
        assert_eq!(grid_value(1e6, true), 625_000.0); // 5 Mbps
    }
}
