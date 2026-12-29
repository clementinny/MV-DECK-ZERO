//! Logic: what the eight lines of the probe board did, and what was said.
use super::widgets::{self, button, chip, eyebrow, paragraph, toggle, Tone};
use crate::i18n::t as tr;
use crate::model::{Action, ProbeCommand as Cmd};
use crate::probe::{Probe, Window};
use crate::theme::*;
use egui::{pos2, vec2, Align2, Color32, Rect, Sense, Stroke, Ui, UiBuilder};
use mv_deck::logic::{Capture, Kind, LINES};
use mv_deck::probe::{Level, RATES};

/// The state in one word, for all pages of the board and for the launcher.
pub fn word(p: &Probe) -> (&'static str, Color32) {
    if p.example {
        ("INVENTED CIRCUIT", AMBER)
    } else if p.board.is_none() {
        ("NO PROBE BOARD", FAINT)
    } else if p.busy {
        ("WORKING", AMBER)
    } else {
        ("READY", MINT)
    }
}

/// The state, VT and what the board said, at the top of the right card.
/// Returns where it ends.
pub fn head(ui: &mut Ui, a: Rect, p: &Probe) -> f32 {
    let (w, color) = word(p);
    let r = chip(ui, a.min, Align2::LEFT_TOP, tr(w), color, false);
    widgets::announce(ui, r, "probe-state", tr(w));
    let mut y = a.top() + 32.0;
    if p.status.is_some() {
        let given = match p.level() {
            Level::Off => "",
            _ => tr("given by the deck"),
        };
        let vt = p.vt();
        let volts = format!("VT {}.{:02} V", vt / 1000, vt % 1000 / 10);
        let color = if vt < 1_650 { FAINT } else { TEXT };
        let r = widgets::paragraph_strong(ui, pos2(a.left(), y), a.width(), &volts, 18.0, color);
        let line = Rect::from_min_size(pos2(a.left(), y), vec2(a.width(), r));
        widgets::announce(ui, line, "probe-vt", &volts);
        ui.painter().text(
            line.right_center(),
            Align2::RIGHT_CENTER,
            given,
            body(13.0),
            ORANGE,
        );
        y += r + 4.0;
    }
    if let Some(n) = &p.note {
        let text = n.text();
        let h = paragraph(ui, pos2(a.left(), y), a.width(), &text, 14.0, ORANGE);
        let r = Rect::from_min_size(pos2(a.left(), y), vec2(a.width(), h));
        widgets::announce(ui, r, "probe-note", &text);
        y += h + 4.0;
    }
    y + 4.0
}

/// What a page without a board says, and the key for the example.
pub fn absent(ui: &mut Ui, area: Rect, p: &Probe) -> Vec<Action> {
    let mut out = Vec::new();
    let a = widgets::card(ui, area);
    let y = head(ui, a, p);
    let text = tr("The probe board is not connected. It is the small board behind the sockets PROBE and FLASH, and it appears here by itself.");
    let w = a.width().min(560.0);
    let h = paragraph(ui, pos2(a.left(), y + 10.0), w, text, 16.0, MUTED);
    let r = Rect::from_min_size(pos2(a.left(), y + 10.0), vec2(w, h));
    widgets::announce(ui, r, "probe-absent", text);
    let r = Rect::from_min_size(pos2(a.left(), y + h + 30.0), vec2(240.0, TOUCH));
    let mut u = ui.new_child(UiBuilder::new().max_rect(r));
    if button(&mut u, tr("Show an example"), Tone::Primary, r.size()).clicked() {
        out.push(Action::Probe(Cmd::Example(true)));
    }
    out
}

/// A key at `r`. Returns whether it was pressed.
pub fn key(ui: &mut Ui, r: Rect, text: &str, tone: Tone, on: bool) -> bool {
    let mut u = ui.new_child(UiBuilder::new().max_rect(r));
    if !on {
        u.disable();
    }
    button(&mut u, text, tone, r.size()).clicked()
}

fn rate_name(r: u32) -> String {
    if r >= 1_000_000 {
        format!("{} MHz", r / 1_000_000)
    } else {
        format!("{} kHz", r / 1_000)
    }
}

/// A length of time with the unit that suits it.
fn time(s: f64) -> String {
    let (v, unit) = match s.abs() {
        a if a >= 1.0 => (s, "s"),
        a if a >= 1e-3 => (s * 1e3, "ms"),
        a if a >= 1e-6 => (s * 1e6, "µs"),
        _ => (s * 1e9, "ns"),
    };
    let text = format!("{v:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{text} {unit}")
}

fn colour(kind: Kind) -> Color32 {
    match kind {
        Kind::Uart => MINT,
        Kind::I2c => AMBER,
        Kind::Spi => TEXT,
    }
}

const NAMES: f32 = 62.0;

/// One line's course, one stroke for each column at most.
fn course(ui: &Ui, r: Rect, c: &Capture, line: usize, w: Window) {
    let p = ui.painter().with_clip_rect(r.expand(1.0));
    let (hi, lo) = (r.top(), r.bottom());
    let step = w.span / f64::from(r.width());
    let at = |k: f32| w.from + f64::from(k) * step;
    let stroke = Stroke::new(1.5, TEXT);
    let mut points = Vec::new();
    let mut before = c.high(line, w.from as usize);
    points.push(pos2(r.left(), if before { hi } else { lo }));
    for k in 0..r.width() as usize {
        let (from, to) = (at(k as f32) as usize, at(k as f32 + 1.0) as usize);
        let end = to.max(from + 1).min(c.samples.len());
        let x = r.left() + k as f32;
        let changes = (from..end).filter(|i| {
            let now = c.high(line, *i);
            std::mem::replace(&mut before, now) != now
        });
        match changes.count() {
            0 => {}
            1 => {
                let y = |high| if high { hi } else { lo };
                points.push(pos2(x, y(!before)));
                points.push(pos2(x, y(before)));
            }
            // Too quick to see: a filled place.
            _ => {
                p.line_segment([pos2(x, hi), pos2(x, lo)], Stroke::new(1.0, MUTED));
                points.push(pos2(x, if before { hi } else { lo }));
            }
        }
    }
    points.push(pos2(r.right(), if before { hi } else { lo }));
    p.line(points, stroke);
}

fn chart(ui: &mut Ui, area: Rect, p: &Probe, c: &Capture) -> Vec<Cmd> {
    let mut out = Vec::new();
    let w = p.window;
    let plot = Rect::from_min_max(pos2(area.left() + NAMES, area.top() + 22.0), area.max);
    let hit = ui.interact(plot, ui.scope_id().with("logic-chart"), Sense::drag());
    hit.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, tr("Signals")));
    let d = hit.drag_delta().x;
    if d != 0.0 {
        out.push(Cmd::Slide((-d / plot.width() * 1000.0) as i32));
    }
    let x = |s: f64| plot.left() + ((s - w.from) / w.span) as f32 * plot.width();
    // The scale: a round step with five to twelve lines.
    let seconds = w.span / f64::from(c.rate);
    let raw = seconds / 6.0;
    let ten = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|k| k * ten)
        .find(|s| *s >= raw)
        .unwrap_or(ten);
    let begin = w.from / f64::from(c.rate);
    let mut k = (begin / step).ceil();
    while k * step <= begin + seconds {
        let at = x(k * step * f64::from(c.rate));
        ui.painter()
            .vline(at, plot.y_range(), Stroke::new(1.0, BORDER));
        if at < plot.right() - 30.0 {
            ui.painter().text(
                pos2(at, area.top()),
                Align2::LEFT_TOP,
                time(k * step),
                body(12.0),
                FAINT,
            );
        }
        k += 1.0;
    }
    let row = plot.height() / LINES as f32;
    for line in 0..LINES {
        let top = plot.top() + row * line as f32;
        let part = p.decoded.iter().find_map(|d| {
            let (_, name) = d.lines.iter().find(|l| l.0 == line)?;
            Some((d, *name))
        });
        let color = part.map_or(FAINT, |(d, _)| colour(d.kind));
        let left = pos2(area.left(), top + row * 0.62);
        ui.painter().text(
            left,
            Align2::LEFT_CENTER,
            format!("D{line}"),
            strong(14.0),
            color,
        );
        if let Some((_, name)) = part {
            ui.painter().text(
                left + vec2(24.0, 0.0),
                Align2::LEFT_CENTER,
                name,
                body(11.0),
                color,
            );
        }
        let wave = Rect::from_min_max(
            pos2(plot.left(), top + row * 0.46),
            pos2(plot.right(), top + row * 0.86),
        );
        course(ui, wave, c, line, w);
        let Some((d, _)) = part else { continue };
        let clip = ui.painter().with_clip_rect(plot);
        let mut free = f32::MIN;
        for m in d.marks.iter().filter(|m| m.line == line) {
            let (a, b) = (x(m.from as f64), x(m.to as f64));
            if b < plot.left() || a > plot.right() {
                continue;
            }
            let color = if m.bad { ORANGE } else { colour(d.kind) };
            let bar = Rect::from_min_max(
                pos2(a, top + row * 0.36),
                pos2(b.max(a + 1.0), top + row * 0.40),
            );
            clip.rect_filled(bar, 0, color);
            // Text only where it has room.
            let text = clip.layout_no_wrap(m.text.clone(), strong(12.0), color);
            let at = ((a + b) / 2.0 - text.size().x / 2.0).max(a);
            if at > free + 3.0 {
                free = at + text.size().x;
                clip.galley(pos2(at, top + row * 0.02), text, color);
            }
        }
    }
    out
}

pub fn show(ui: &mut Ui, area: Rect, p: &Probe) -> Vec<Action> {
    let there = p.board.is_some() || p.example;
    if !there && p.capture.is_none() {
        return absent(ui, area, p);
    }
    let mut out = Vec::new();
    let right = Rect::from_min_max(pos2(area.right() - 270.0, area.top()), area.max);
    let left = Rect::from_min_max(area.min, pos2(right.left() - 10.0, area.bottom()));

    let a = widgets::card(ui, right);
    let mut y = head(ui, a, p);
    let row = |y: f32, k: usize, n: usize| {
        let w = (a.width() - 6.0 * (n - 1) as f32) / n as f32;
        Rect::from_min_size(pos2(a.left() + k as f32 * (w + 6.0), y), vec2(w, TOUCH))
    };
    let go = if p.busy { tr("Stop") } else { tr("Capture") };
    let tone = if p.busy { Tone::Normal } else { Tone::Primary };
    if key(ui, row(y, 0, 1), go, tone, there) {
        out.push(if p.busy { Cmd::Stop } else { Cmd::Capture });
    }
    y += TOUCH + 10.0;
    eyebrow(ui, pos2(a.left(), y), tr("SAMPLES A SECOND"), MUTED);
    y += 18.0;
    if key(ui, row(y, 0, 4), "−", Tone::Normal, p.rate > 0 && !p.busy) {
        out.push(Cmd::Rate(p.rate as u8 - 1));
    }
    let name = rate_name(RATES[p.rate]);
    let both = row(y, 1, 4).union(row(y, 2, 4));
    ui.painter().text(
        both.center(),
        Align2::CENTER_CENTER,
        &name,
        strong(16.0),
        TEXT,
    );
    widgets::announce(ui, both, "logic-rate", &name);
    let more = p.rate + 1 < RATES.len() && !p.busy;
    if key(ui, row(y, 3, 4), "+", Tone::Normal, more) {
        out.push(Cmd::Rate(p.rate as u8 + 1));
    }
    y += TOUCH + 10.0;
    eyebrow(ui, pos2(a.left(), y), tr("BEGIN"), MUTED);
    y += 18.0;
    let begin = p.trigger.map_or(tr("At once").to_owned(), |t| {
        crate::tf!("Edge on {}", format!("D{}", t.line))
    });
    let edge = match p.trigger {
        Some(t) if t.rising => tr("Rising"),
        _ => tr("Falling"),
    };
    if key(ui, row(y, 0, 2), &begin, Tone::Normal, !p.busy) {
        out.push(Cmd::Trigger);
    }
    if key(
        ui,
        row(y, 1, 2),
        edge,
        Tone::Normal,
        p.trigger.is_some() && !p.busy,
    ) {
        out.push(Cmd::Edge);
    }
    y += TOUCH + 10.0;
    eyebrow(ui, pos2(a.left(), y), tr("LOOK FOR"), MUTED);
    y += 18.0;
    let kinds = [
        (tr("All"), None),
        ("UART", Some(Kind::Uart)),
        ("I²C", Some(Kind::I2c)),
        ("SPI", Some(Kind::Spi)),
    ];
    for (k, (name, kind)) in kinds.into_iter().enumerate() {
        let r = row(y, k, 4);
        let mut u = ui.new_child(UiBuilder::new().max_rect(r));
        if toggle(&mut u, name, p.only == kind, r.size()).clicked() {
            out.push(Cmd::Look(kind));
        }
    }
    let low = a.bottom() - TOUCH;
    if p.example && key(ui, row(low, 0, 2), tr("End example"), Tone::Normal, true) {
        out.push(Cmd::Example(false));
    }
    let r = if p.example {
        row(low, 1, 2)
    } else {
        row(low, 0, 1)
    };
    if key(ui, r, tr("Save"), Tone::Normal, p.capture.is_some()) {
        out.push(Cmd::Save);
    }

    let b = widgets::card(ui, left);
    let Some(c) = &p.capture else {
        let text = if p.busy {
            tr("Waiting for the edge and for the samples…")
        } else {
            tr("Connect GND first, then VT to the supply of the circuit, then the lines. Never on anything joined to the mains. Then press Capture.")
        };
        let r = Rect::from_center_size(b.center(), vec2(440.0, 80.0));
        paragraph(ui, r.min, r.width(), text, 16.0, MUTED);
        widgets::announce(ui, r, "logic-hint", text);
        return out.into_iter().map(Action::Probe).collect();
    };
    let foot = b.bottom() - TOUCH;
    let plot = Rect::from_min_max(b.min, pos2(b.right(), foot - 10.0));
    out.extend(chart(ui, plot, p, c));
    // What was understood, in one line.
    let mut said: Vec<String> = Vec::new();
    for d in &p.decoded {
        said.push(match d.kind {
            Kind::Uart => format!("UART D{} {} baud", d.lines[0].0, d.baud),
            k => k.name().to_owned(),
        });
    }
    let found = if said.is_empty() {
        tr("Nothing understood. Try more samples a second.").to_owned()
    } else {
        said.join(" · ")
    };
    let keys = 4.0 * (TOUCH + 6.0) + 60.0;
    let r = Rect::from_min_max(pos2(b.left(), foot), pos2(b.right() - keys, b.bottom()));
    paragraph(ui, r.min + vec2(0.0, 4.0), r.width(), &found, 14.0, MUTED);
    widgets::announce(ui, r, "logic-found", &found);
    let mut x = b.right() - keys + 6.0;
    let mut small = |ui: &mut Ui, text: &str, name: &str, wide: f32| {
        let r = Rect::from_min_size(pos2(x, foot), vec2(wide, TOUCH));
        x += wide + 6.0;
        let mut u = ui.new_child(UiBuilder::new().max_rect(r));
        let k = button(&mut u, text, Tone::Normal, r.size());
        widgets::name(&k, name);
        k.clicked()
    };
    if small(ui, "‹", tr("Earlier"), TOUCH) {
        out.push(Cmd::Slide(-500));
    }
    if small(ui, "›", tr("Later"), TOUCH) {
        out.push(Cmd::Slide(500));
    }
    if small(ui, "−", tr("Farther"), TOUCH) {
        out.push(Cmd::Zoom(-2));
    }
    if small(ui, "+", tr("Closer"), TOUCH) {
        out.push(Cmd::Zoom(2));
    }
    if small(ui, tr("Whole"), tr("Whole"), 54.0) {
        out.push(Cmd::Whole);
    }
    out.into_iter().map(Action::Probe).collect()
}
