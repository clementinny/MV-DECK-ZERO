//! Hidden devices: lenses in the camera's picture, transmitters that are new
//! in the room, and Bluetooth trackers.
use super::widgets::{self, button, chip, eyebrow, paragraph, toggle, Tone};
use crate::bluetooth::{Bluetooth, SEARCH_S};
use crate::camera::{Camera, State};
use crate::hidden::{Hidden, Tab};
use crate::i18n::t as tr;
use crate::model::{Action, BluetoothCommand, HiddenCommand as Cmd};
use crate::theme::*;
use egui::{pos2, vec2, Align2, Color32, Rect, Sense, Stroke, Ui, UiBuilder};
use mv_deck::hidden::{Find, Follow, Kind, Range, Where};
use std::time::Instant;

const ROW: f32 = 54.0;

/// The state in one word, for here and the launcher.
pub fn word(h: &Hidden) -> (&'static str, Color32) {
    if h.flat.is_some() {
        ("INVENTED FLAT", AMBER)
    } else if h.listens() {
        ("LISTENING", MINT)
    } else {
        ("", FAINT)
    }
}

fn key(ui: &mut Ui, r: Rect, text: &str, tone: Tone, on: bool) -> bool {
    let mut u = ui.new_child(UiBuilder::new().max_rect(r));
    if !on {
        u.disable();
    }
    button(&mut u, text, tone, r.size()).clicked()
}

/// What no search can promise. On every tab, because it matters most.
fn no_proof(ui: &mut Ui, a: Rect, text: &str) -> f32 {
    let text = crate::tf!("Finding nothing is no proof. {}", text);
    let size = 13.0;
    let g = ui
        .painter()
        .layout(text.clone(), body(size), AMBER, a.width());
    let top = a.bottom() - g.size().y;
    paragraph(ui, pos2(a.left(), top), a.width(), &text, size, AMBER);
    top
}

pub fn show(ui: &mut Ui, area: Rect, h: &Hidden, c: &Camera, b: &Bluetooth) -> Vec<Action> {
    let mut out = Vec::new();
    let tabs = [
        (Tab::Lenses, tr("Lenses")),
        (Tab::Transmitters, tr("Transmitters")),
        (Tab::Objects, tr("Objects")),
        (Tab::Trackers, tr("Trackers")),
    ];
    let mut u = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_size(area.min, vec2(area.width(), TOUCH)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    u.spacing_mut().item_spacing.x = 8.0;
    for (tab, name) in tabs {
        if toggle(&mut u, name, h.tab == tab, vec2(140.0, TOUCH)).clicked() {
            out.push(Action::Hidden(Cmd::Tab(tab)));
        }
    }
    let example = h.flat.is_some();
    let text = if example {
        tr("End example")
    } else {
        tr("Show an example")
    };
    let r = Rect::from_min_size(pos2(area.right() - 190.0, area.top()), vec2(190.0, TOUCH));
    if key(ui, r, text, Tone::Quiet, true) {
        out.push(Action::Hidden(Cmd::Example(!example)));
    }
    if example {
        let (w, color) = word(h);
        let at = pos2(r.left() - 10.0, r.center().y);
        let r = chip(ui, at, Align2::RIGHT_CENTER, tr(w), color, false);
        widgets::announce(ui, r, "hidden-state", tr(w));
    }
    let below = Rect::from_min_max(pos2(area.left(), area.top() + TOUCH + 10.0), area.max);
    match h.tab {
        Tab::Lenses => lenses(ui, below, h, c, &mut out),
        Tab::Transmitters | Tab::Objects => transmitters(ui, below, h, &mut out),
        Tab::Trackers => trackers(ui, below, h, b, &mut out),
    }
    out
}

fn lenses(ui: &mut Ui, area: Rect, h: &Hidden, c: &Camera, out: &mut Vec<Action>) {
    let left = Rect::from_min_size(area.min, vec2(area.height() * 4.0 / 3.0, area.height()));
    ui.painter().rect_filled(left, 0, CARD);
    let shown = super::camera::picture(ui, left, c);
    let state = c.state(Instant::now());
    if c.picture.is_none() {
        let text = match &state {
            State::Failed(why) => why.as_str(),
            State::Silent => tr("The camera sends nothing. Pull its plug out and in again."),
            State::Starting => tr("Waiting for the first picture…"),
            _ if cfg!(windows) => tr("The camera works only on the deck, under Linux."),
            _ => tr("No USB camera is connected. It appears here by itself."),
        };
        let r = Rect::from_center_size(left.center(), vec2(380.0, 60.0));
        paragraph(ui, r.min, r.width(), text, 16.0, MUTED);
        widgets::announce(ui, r, "hidden-camera-why", text);
    }
    let p = ui.painter().with_clip_rect(shown);
    for g in &h.glints {
        let [x, y] = c.shown_at(g.at);
        let at = shown.min + vec2(x * shown.width(), y * shown.height());
        p.circle_stroke(at, 17.0, Stroke::new(5.0, BG));
        p.circle_stroke(at, 17.0, Stroke::new(2.5, ORANGE));
    }

    let right = Rect::from_min_max(pos2(left.right() + 10.0, area.top()), area.max);
    let a = widgets::card(ui, right);
    eyebrow(ui, a.left_top(), tr("SHINES BACK"), MUTED);
    let n = h.glints.len();
    let color = if n > 0 { ORANGE } else { TEXT };
    let r = ui.painter().text(
        pos2(a.left(), a.top() + 18.0),
        Align2::LEFT_TOP,
        n.to_string(),
        display(52.0),
        color,
    );
    widgets::announce(ui, r, "hidden-lenses", &n.to_string());
    let mut y = a.top() + 80.0;
    let text = if n > 0 {
        tr("Go nearer and look at each ring with your own eyes. Glasses, cat's eyes on shoes and small screws shine too.")
    } else if h.lenses.pairs() > 0 {
        tr("Looking. A lens shows only when the deck is almost straight in front of it.")
    } else {
        tr("The lamp beside the lens blinks, and what blinks with it is marked.")
    };
    y += paragraph(ui, pos2(a.left(), y), a.width(), text, 15.0, TEXT) + 12.0;
    let text = tr("Make the room dark. Hold the deck still at the height of your eyes, one to three metres away, and turn it slowly after every few seconds.");
    y += paragraph(ui, pos2(a.left(), y), a.width(), text, 14.0, MUTED) + 12.0;
    // Another camera has no lamp, and would never find anything.
    let own = c
        .found
        .get(c.chosen)
        .is_none_or(|f| f.name.starts_with("MV-DECK"));
    if !own && h.flat.is_none() {
        let text = tr("This is not the deck's own camera. Without its lamp nothing can be found.");
        let r = paragraph(ui, pos2(a.left(), y), a.width(), text, 14.0, ORANGE);
        let r = Rect::from_min_size(pos2(a.left(), y), vec2(a.width(), r));
        widgets::announce(ui, r, "hidden-no-lamp", text);
    }
    let top = no_proof(
        ui,
        a,
        tr("A lens behind dark glass or aimed elsewhere stays unseen."),
    );
    let r = Rect::from_min_size(pos2(a.left(), top - TOUCH - 10.0), vec2(a.width(), TOUCH));
    if key(ui, r, tr("Look anew"), Tone::Normal, c.picture.is_some()) {
        out.push(Action::Hidden(Cmd::Anew));
    }
}

fn mhz(khz: u32) -> String {
    format!("{:.2} MHz", f64::from(khz) / 1e3)
}

/// What usually sends there.
fn meaning(f: &Find) -> &'static str {
    match f.kind {
        Kind::Broadcast => {
            tr("Between the radio stations: a simple radio microphone, or a station")
        }
        Kind::Short => tr("Radio microphone, sensor or remote control"),
        Kind::Phone => tr("A phone, or a bug or GPS tracker with a SIM"),
        Kind::Clock => tr("A clock inside: something in it is running"),
    }
}

fn transmitters(ui: &mut Ui, area: Rect, h: &Hidden, out: &mut Vec<Action>) {
    let mut act = |c: Cmd| out.push(Action::Hidden(c));
    let left = Rect::from_min_max(area.min, pos2(area.left() + 330.0, area.bottom()));
    let a = widgets::card(ui, left);
    let s = &h.survey;
    let running = s.running();
    let mut y = a.top();
    let third = vec2((a.width() - 12.0) / 3.0, TOUCH);
    let near = h.tab == Tab::Objects;
    if near {
        let text = tr("An experiment. No real recorder was tried yet, so do not rely on it.");
        let n = paragraph(ui, pos2(a.left(), y), a.width(), text, 14.0, ORANGE);
        let r = Rect::from_min_size(pos2(a.left(), y), vec2(a.width(), n));
        widgets::announce(ui, r, "hidden-experiment", text);
        y += n + 12.0;
    } else {
        for (k, r) in Range::ALL.into_iter().enumerate() {
            let name = match r {
                Range::All => tr("All"),
                Range::Microphones => tr("Radio"),
                Range::Phones => tr("SIM"),
                Range::Object => tr("Objects"),
            };
            let at = pos2(a.left() + k as f32 * (third.x + 6.0), y);
            let mut u = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(at, third)));
            if toggle(&mut u, name, s.range() == r, third).clicked() {
                act(Cmd::Range(r));
            }
        }
        y += TOUCH + 12.0;
    }
    let wide = |y: f32| Rect::from_min_size(pos2(a.left(), y), vec2(a.width(), TOUCH));
    let steps = if near {
        [
            (
                Where::Before,
                tr("1 · Loop in the air"),
                tr("At arm's length from the object. The deck stays where it is, for two passes."),
            ),
            (
                Where::Room,
                tr("2 · Loop at the object"),
                tr("Lay the loop flat on it, for at least three passes. Then try its other sides."),
            ),
        ]
    } else {
        [
            (
                Where::Before,
                tr("1 · Listen elsewhere"),
                tr("Outside the building, at least 50 m away, for two passes."),
            ),
            (
                Where::Room,
                tr("2 · Listen in the room"),
                tr("Phones in flight mode. The longer, the better: a SIM sends seldom."),
            ),
        ]
    };
    for (at, name, text) in steps {
        let on = running == Some(at);
        let ready = at == Where::Before || s.passes(Where::Before) > 0;
        let (name, tone) = match (on, ready) {
            (true, _) => (tr("Stop"), Tone::Primary),
            (_, true) if s.passes(at) == 0 => (name, Tone::Primary),
            _ => (name, Tone::Normal),
        };
        if key(ui, wide(y), name, tone, ready && h.follow.is_none()) {
            act(if on { Cmd::Stop } else { Cmd::Start(at) });
        }
        y += TOUCH + 6.0;
        let n = s.passes(at);
        if on || n > 0 {
            let bar = Rect::from_min_size(pos2(a.left(), y), vec2(a.width(), 4.0));
            let p = ui.painter();
            p.rect_filled(bar, 0, GRID);
            let part = if on { s.progress() } else { 1.0 };
            let done = Rect::from_min_size(bar.min, vec2(bar.width() * part, 4.0));
            p.rect_filled(done, 0, if on { MINT } else { MUTED });
            y += 10.0;
            let line = match n {
                1 => tr("1 whole pass").to_owned(),
                n => crate::tf!("{} whole passes", n),
            };
            let r = Rect::from_min_size(pos2(a.left(), y), vec2(a.width(), 18.0));
            y += paragraph(ui, r.min, a.width(), &line, 13.0, MUTED) + 10.0;
            let id = match at {
                Where::Before => "hidden-before",
                Where::Room => "hidden-room",
            };
            widgets::announce(ui, r, id, &line);
        } else {
            y += paragraph(ui, pos2(a.left(), y), a.width(), text, 13.0, MUTED) + 10.0;
        }
    }
    if let Some(t) = &h.trouble {
        let n = paragraph(ui, pos2(a.left(), y), a.width(), t, 14.0, ORANGE);
        let r = Rect::from_min_size(pos2(a.left(), y), vec2(a.width(), n));
        widgets::announce(ui, r, "hidden-trouble", t);
    }
    no_proof(
        ui,
        a,
        if near {
            tr("A recorder that is switched off, shielded or a hand's width away is not heard.")
        } else {
            tr("What only records sends nothing, and above 1.76 GHz the receiver is deaf.")
        },
    );

    let right = Rect::from_min_max(pos2(left.right() + 10.0, area.top()), area.max);
    let b = widgets::card(ui, right);
    if let Some(f) = &h.follow {
        follow(ui, b, f, out);
        return;
    }
    let title = if near {
        tr("FROM THE OBJECT")
    } else {
        tr("NEW IN THE ROOM")
    };
    eyebrow(ui, b.left_top(), title, MUTED);
    if h.finds.is_empty() {
        let text = match (s.passes(Where::Room), near) {
            (0, false) => tr("First the deck learns what is normal around here. Then it shows only what is new in the room, or much stronger."),
            (0, true) => tr("For things that should have nothing running in them: a picture frame, a toy, a power strip, the underside of a table. Clocks and chargers always have. Put a small loop of coaxial cable on the RTL-SDR instead of its antenna."),
            (_, false) => tr("Nothing new was heard so far."),
            (1 | 2, true) => tr("Nothing yet. Keep the loop there for some more passes."),
            (_, true) => tr("Nothing is heard from this side of the object."),
        };
        let at = b.left_top() + vec2(0.0, 28.0);
        let n = paragraph(ui, at, b.width(), text, 16.0, MUTED);
        let r = Rect::from_min_size(at, vec2(b.width(), n));
        widgets::announce(ui, r, "hidden-nothing", text);
        return;
    }
    let mut top = 24.0;
    if near {
        let text = match h.clock {
            Some(hz) => crate::tf!(
                "Something in it is running, on a clock of {} MHz as used for sound. Recorders have one, but so have phones, radios and computers. Open it only if it is yours.",
                format!("{:.3}", f64::from(hz) / 1e6)
            ),
            None => tr("Something in it is running. Whether that is normal for this thing, only you can judge.").to_owned(),
        };
        let at = b.left_top() + vec2(0.0, top);
        let color = if h.clock.is_some() { ORANGE } else { TEXT };
        let n = paragraph(ui, at, b.width(), &text, 16.0, color);
        let r = Rect::from_min_size(at, vec2(b.width(), n));
        widgets::announce(ui, r, "hidden-verdict", &text);
        top += n + 10.0;
    }
    let list = Rect::from_min_max(b.min + vec2(0.0, top), b.max);
    let mut u = ui.new_child(UiBuilder::new().max_rect(list));
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(&mut u, |ui| {
            for (k, f) in h.finds.iter().enumerate().take(40) {
                let size = vec2(list.width(), ROW);
                let (r, hit) = ui.allocate_exact_size(size, Sense::click());
                let name = mhz(f.peak_khz);
                widgets::name(&hit, &name);
                if hit.has_focus() {
                    widgets::focus_ring(ui, &hit);
                }
                let p = ui.painter();
                p.hline(r.x_range(), r.bottom(), Stroke::new(1.0, GRID));
                let at = |x: f32, y: f32| r.left_top() + vec2(x, y);
                p.text(at(4.0, 6.0), Align2::LEFT_TOP, &name, strong(18.0), TEXT);
                p.text(
                    at(4.0, 31.0),
                    Align2::LEFT_TOP,
                    super::truncate(meaning(f), 62),
                    body(13.0),
                    MUTED,
                );
                p.text(
                    r.right_top() + vec2(-8.0, 5.0),
                    Align2::RIGHT_TOP,
                    format!("+{:.0} dB", f.more_db),
                    display(22.0),
                    ORANGE,
                );
                p.text(
                    r.right_top() + vec2(-8.0, 32.0),
                    Align2::RIGHT_TOP,
                    crate::tf!("in {} of {}", f.heard, heard_of(h)),
                    body(12.5),
                    FAINT,
                );
                if hit.clicked() {
                    out.push(Action::Hidden(Cmd::Follow(k)));
                }
            }
        });
}

/// Passes in the room, the one that is under way included.
fn heard_of(h: &Hidden) -> u32 {
    let s = &h.survey;
    s.passes(Where::Room) + u32::from(s.running() == Some(Where::Room))
}

fn follow(ui: &mut Ui, b: Rect, f: &Follow, out: &mut Vec<Action>) {
    let title = crate::tf!("FOLLOWING · {}", mhz(f.khz));
    let r = eyebrow(ui, b.left_top(), &title, MUTED);
    widgets::announce(ui, r, "hidden-follow", &title);
    let value = f
        .now()
        .map_or("—".into(), |v| format!("{v:.0} dB").replace('-', "−"));
    ui.painter().text(
        pos2(b.left(), b.top() + 18.0),
        Align2::LEFT_TOP,
        value,
        display(56.0),
        TEXT,
    );
    let (word, color) = match f.trend() {
        Some(t) if t > 1.5 => (tr("Stronger: you come nearer"), MINT),
        Some(t) if t < -1.5 => (tr("Weaker: you go away from it"), ORANGE),
        Some(_) => (tr("The same. Walk on, slowly"), MUTED),
        None => (tr("Listening…"), MUTED),
    };
    let r = ui.painter().text(
        pos2(b.right(), b.top() + 36.0),
        Align2::RIGHT_TOP,
        word,
        strong(19.0),
        color,
    );
    widgets::announce(ui, r, "hidden-trend", word);
    let low = b.bottom() - TOUCH;
    let plot = Rect::from_min_max(pos2(b.left(), b.top() + 92.0), pos2(b.right(), low - 62.0));
    let p = ui.painter();
    p.rect_filled(plot, 0, BG);
    // The strongest so far reaches the top.
    let span = 45.0;
    let step = plot.width() / 160.0;
    for (k, v) in f.past.iter().enumerate() {
        let part = ((v - f.best + span) / span).clamp(0.02, 1.0);
        let x = plot.right() - (f.past.len() - k) as f32 * step;
        let bar = Rect::from_min_max(
            pos2(x, plot.bottom() - part * plot.height()),
            pos2(x + step - 1.0, plot.bottom()),
        );
        p.rect_filled(bar, 0, if part > 0.95 { MINT } else { MUTED });
    }
    let text = tr("Walk slowly and hold the deck the same way. Your body weakens the signal: turn round to feel the direction. A SIM sends seldom, so wait at each place.");
    paragraph(ui, pos2(b.left(), low - 54.0), b.width(), text, 13.5, MUTED);
    let r = Rect::from_min_size(pos2(b.left(), low), vec2(220.0, TOUCH));
    if key(ui, r, tr("Back to the list"), Tone::Normal, true) {
        out.push(Action::Hidden(Cmd::Stop));
    }
}

fn trackers(ui: &mut Ui, area: Rect, h: &Hidden, bt: &Bluetooth, out: &mut Vec<Action>) {
    let left = Rect::from_min_max(area.min, pos2(area.left() + 330.0, area.bottom()));
    let a = widgets::card(ui, left);
    eyebrow(ui, a.left_top(), tr("BLUETOOTH TAGS"), MUTED);
    let mut y = a.top() + 24.0;
    let on = matches!(&bt.report, Some(Ok(r)) if r.adapters.first().is_some_and(|a| a.powered));
    let label = match bt.searching() {
        Some(s) => crate::tf!("Stop · {} s left", s),
        None => crate::tf!("Search for {} s", SEARCH_S),
    };
    let r = Rect::from_min_size(pos2(a.left(), y), vec2(a.width(), TOUCH));
    if key(ui, r, &label, Tone::Primary, on && h.flat.is_none()) {
        out.push(Action::Bluetooth(BluetoothCommand::Search));
    }
    y += TOUCH + 10.0;
    let trouble = match &bt.report {
        _ if h.flat.is_some() => None,
        Some(Err(e)) => Some(e.clone()),
        Some(Ok(r)) if r.adapters.is_empty() => Some(tr("No Bluetooth adapter found.").into()),
        Some(Ok(_)) if !on => Some(tr("Bluetooth is switched off.").into()),
        _ => bt.message.clone(),
    };
    if let Some(t) = trouble {
        y += paragraph(ui, pos2(a.left(), y), a.width(), &t, 15.0, ORANGE) + 10.0;
    }
    let text = tr("AirTags and similar tags name their kind while they are away from their owner. Search here, then again some streets away: what is still with you travels with you.");
    y += paragraph(ui, pos2(a.left(), y), a.width(), text, 14.0, TEXT) + 10.0;
    let text = tr("Tags change their address, so one tag can appear twice.");
    paragraph(ui, pos2(a.left(), y), a.width(), text, 13.0, MUTED);
    no_proof(
        ui,
        a,
        tr("A GPS tracker with a SIM is no tag: look for it under Transmitters, in the car with the engine running."),
    );

    let right = Rect::from_min_max(pos2(left.right() + 10.0, area.top()), area.max);
    let b = widgets::card(ui, right);
    let title = crate::tf!("NEAR YOU · {}", h.trackers.len());
    let r = eyebrow(ui, b.left_top(), &title, MUTED);
    widgets::announce(ui, r, "hidden-trackers", &title);
    if h.trackers.is_empty() {
        let text = tr("No tag was heard. Search several times: some send only every few seconds.");
        paragraph(
            ui,
            b.left_top() + vec2(0.0, 28.0),
            b.width(),
            text,
            16.0,
            MUTED,
        );
        return;
    }
    let mut y = b.top() + 24.0;
    let now = Instant::now();
    for t in &h.trackers {
        if y + ROW > b.bottom() {
            break;
        }
        let r = Rect::from_min_size(pos2(b.left(), y), vec2(b.width(), ROW));
        let p = ui.painter();
        p.hline(r.x_range(), r.bottom(), Stroke::new(1.0, GRID));
        p.text(
            r.left_top() + vec2(4.0, 6.0),
            Align2::LEFT_TOP,
            crate::i18n::td(t.kind.name()),
            strong(18.0),
            TEXT,
        );
        let minutes = now.saturating_duration_since(t.since).as_secs() / 60;
        let since = match minutes {
            0 => tr("just heard").to_owned(),
            n => crate::tf!("first heard {} min ago", n),
        };
        p.text(
            r.left_top() + vec2(4.0, 31.0),
            Align2::LEFT_TOP,
            format!("{} · {since}", t.address),
            body(13.0),
            MUTED,
        );
        p.text(
            r.right_center() - vec2(8.0, 0.0),
            Align2::RIGHT_CENTER,
            t.rssi
                .map_or("—".into(), |v| format!("{v} dBm").replace('-', "−")),
            display(22.0),
            TEXT,
        );
        y += ROW;
    }
}
