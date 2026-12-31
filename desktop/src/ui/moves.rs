//! Moves: what the deck does when a hand picks it up, turns it on its face,
//! shakes or drops it, and the guard.
use super::widgets::{self, button, chip, eyebrow, paragraph, toggle, Tone};
use crate::i18n::t as tr;
use crate::live::Live;
use crate::model::{Action, MovesCommand as Cmd};
use crate::moves::{Moves, Shake, Watching};
use crate::settings::Settings;
use crate::theme::*;
use egui::{pos2, vec2, Align2, Color32, Rect, Ui, UiBuilder};
use mv_deck::handling::{Gesture, Place};
use std::time::Instant;

pub fn word(link: &Live, m: &Moves) -> (&'static str, Color32) {
    let motion = &link.devices.motion;
    match m.guard.state {
        Watching::Off => {}
        Watching::Arming(_) => return ("GUARD STARTS", AMBER),
        Watching::Armed => return ("GUARD ON", MINT),
        Watching::Warned(_) | Watching::Loud(_) => return ("MOVED", ORANGE),
    }
    if !link.running() {
        ("NO CONTROLLER", FAINT)
    } else if motion.up(link.now_us()).is_none() {
        ("NO READINGS", FAINT)
    } else if motion.handling.on_face() {
        ("ON ITS FACE", AMBER)
    } else {
        match motion.handling.place() {
            Place::Unknown => ("WAITS UNTIL IT LIES STILL", FAINT),
            Place::Lying => ("LIES STILL", MINT),
            Place::Moving => ("IN MOTION", AMBER),
        }
    }
}

fn name(g: Gesture) -> &'static str {
    match g {
        Gesture::PickedUp => tr("Picked up"),
        Gesture::PutDown => tr("Put down"),
        Gesture::FaceDown => tr("On its face"),
        Gesture::FaceUp => tr("Turned up again"),
        Gesture::Shaken => tr("Shaken"),
        Gesture::Fell => tr("Fell"),
    }
}

fn word_on(on: bool) -> &'static str {
    if on {
        tr("On")
    } else {
        tr("Off")
    }
}

fn shake_name(s: Shake) -> &'static str {
    match s {
        Shake::Nothing => tr("Nothing"),
        Shake::Torch => tr("Torch"),
        Shake::Moment => tr("Save the moment"),
        Shake::Lights => tr("Other lights"),
        Shake::Radio => tr("Radio silent"),
    }
}

pub fn show(
    ui: &mut Ui,
    area: Rect,
    link: &Live,
    m: &Moves,
    set: &Settings,
    pin: bool,
) -> Vec<Action> {
    let mut out = Vec::new();
    let left = Rect::from_min_max(area.min, pos2(area.left() + 330.0, area.bottom()));
    let right = Rect::from_min_max(pos2(left.right() + 10.0, area.top()), area.max);
    let a = widgets::card(ui, left);
    let (w, color) = word(link, m);
    let r = chip(ui, a.min, Align2::LEFT_TOP, tr(w), color, false);
    widgets::announce(ui, r, "moves-state", tr(w));
    let last = match m.last {
        Some((g, _)) => name(g),
        None => "—",
    };
    eyebrow(ui, pos2(a.left(), a.top() + 36.0), tr("LAST"), MUTED);
    let at = pos2(a.left(), a.top() + 52.0);
    let r = ui
        .painter()
        .text(at, Align2::LEFT_TOP, last, display(30.0), TEXT);
    widgets::announce(ui, r, "moves-last", last);
    let mut y = a.top() + 96.0;
    let text = if link.source.is_hardware() {
        tr("The motion sensor of Tilt feels all this. If on its face is not noticed, lay the deck on its back and press Set level in Tilt.")
    } else {
        tr("The simulated deck moves by itself. Elsewhere in the program only a real one is felt.")
    };
    y += paragraph(ui, pos2(a.left(), y), a.width(), text, 13.0, MUTED) + 16.0;
    guard(ui, a, y, m, pin, &mut out);

    let b = widgets::card(ui, right);
    let act = |c: Cmd, out: &mut Vec<Action>| out.push(Action::Moves(c));
    let r = set.reactions;
    let rows = [
        (
            tr("Picked up, put down"),
            tr("A light runs up the sides, the motor clicks and the screen wakes. Put down, the light runs back."),
            r.lift,
            Cmd::Lift(!r.lift),
            Gesture::PickedUp,
            crate::tf!("Picked up, put down: {}", word_on(r.lift)),
            tr("Try: picked up"),
        ),
        (
            tr("On its face"),
            tr("Screen and lights go out, until it is turned up again. Not while an output is on."),
            r.face,
            Cmd::Face(!r.face),
            Gesture::FaceDown,
            crate::tf!("On its face: {}", word_on(r.face)),
            tr("Try: on its face"),
        ),
        (
            tr("Dropped"),
            tr("Two buzzes, white flashes, and a reminder to look at the battery."),
            r.fall,
            Cmd::Fall(!r.fall),
            Gesture::Fell,
            crate::tf!("Dropped: {}", word_on(r.fall)),
            tr("Try: dropped"),
        ),
    ];
    let mut y = b.top();
    let small = vec2(92.0, TOUCH);
    for (title, text, on, c, g, named, try_name) in rows {
        let keys = b.right() - 2.0 * small.x - 6.0;
        let wide = keys - b.left() - 16.0;
        ui.painter().text(
            pos2(b.left(), y),
            Align2::LEFT_TOP,
            title,
            strong(17.0),
            TEXT,
        );
        paragraph(ui, pos2(b.left(), y + 23.0), wide, text, 13.0, MUTED);
        let r = Rect::from_min_size(pos2(keys, y + 4.0), small);
        let mut u = ui.new_child(UiBuilder::new().max_rect(r).id_salt((title, "on")));
        let label = word_on(on);
        let hit = toggle(&mut u, label, on, small);
        widgets::name(&hit, &named);
        if hit.clicked() {
            act(c, &mut out);
        }
        let r = r.translate(vec2(small.x + 6.0, 0.0));
        let mut u = ui.new_child(UiBuilder::new().max_rect(r).id_salt((title, "try")));
        let hit = button(&mut u, tr("Try"), Tone::Quiet, small);
        widgets::name(&hit, try_name);
        if hit.clicked() {
            act(Cmd::Try(g), &mut out);
        }
        y += 84.0;
    }
    ui.painter().text(
        pos2(b.left(), y),
        Align2::LEFT_TOP,
        tr("Shaken"),
        strong(17.0),
        TEXT,
    );
    y += 26.0;
    let size = vec2((b.width() - 12.0) / 3.0, TOUCH);
    for (k, s) in Shake::ALL.into_iter().enumerate() {
        let at = pos2(
            b.left() + (k % 3) as f32 * (size.x + 6.0),
            y + (k / 3) as f32 * (TOUCH + 6.0),
        );
        let mut u = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(at, size)));
        if toggle(&mut u, shake_name(s), r.shake == s, size).clicked() {
            act(Cmd::Shake(s), &mut out);
        }
    }
    let at = pos2(b.left() + 2.0 * (size.x + 6.0), y + TOUCH + 6.0);
    let mut u = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_size(at, size))
            .id_salt("shake-try"),
    );
    let hit = button(&mut u, tr("Try"), Tone::Quiet, size);
    widgets::name(&hit, tr("Try: shaken"));
    if hit.clicked() {
        act(Cmd::Try(Gesture::Shaken), &mut out);
    }
    y += 2.0 * (TOUCH + 6.0) + 4.0;
    let text = match set.reactions.shake {
        Shake::Nothing => tr("Shaking the deck does nothing."),
        Shake::Torch => {
            tr("All 48 lights in white, for five minutes at most. Shake again to end it.")
        }
        Shake::Moment => {
            tr("The seconds before and after go into a file, as an event of the Timeline.")
        }
        Shake::Lights => tr("The next effect of the running lights, each time."),
        Shake::Radio => tr("The FM radio falls silent. Shake again and it sounds as before."),
    };
    paragraph(ui, pos2(b.left(), y), b.width(), text, 13.0, MUTED);
    out
}

fn guard(ui: &mut Ui, a: Rect, top: f32, m: &Moves, pin: bool, out: &mut Vec<Action>) {
    let g = &m.guard;
    eyebrow(ui, pos2(a.left(), top), tr("GUARD"), MUTED);
    let mut y = top + 20.0;
    let left = g.left(Instant::now());
    let text = match (g.state, left) {
        (Watching::Off, _) if g.moved > 0 => {
            crate::tf!("Off. The deck was moved {} times.", g.moved)
        }
        (Watching::Off, _) => tr("For when you leave the deck on a table: if somebody moves it, it blinks red, buzzes and sounds.").into(),
        (Watching::Arming(_), Some(s)) => crate::tf!("Put it down. It watches in {} s.", s),
        (Watching::Warned(_), Some(s)) => crate::tf!("Moved! Loud in {} s.", s),
        (Watching::Loud(_), _) => tr("Moved! It sounds for a minute.").into(),
        _ => crate::tf!("It watches. Moved so far: {}", g.moved),
    };
    let color = match g.state {
        Watching::Warned(_) | Watching::Loud(_) => ORANGE,
        _ => TEXT,
    };
    let h = paragraph(ui, pos2(a.left(), y), a.width(), &text, 15.0, color);
    let r = Rect::from_min_size(pos2(a.left(), y), vec2(a.width(), h));
    widgets::announce(ui, r, "moves-guard", &text);
    y += h + 10.0;
    let r = Rect::from_min_size(pos2(a.left(), y), vec2(a.width(), TOUCH));
    let (label, tone) = if g.on() {
        (tr("End the guard"), Tone::Primary)
    } else {
        (tr("Guard the deck"), Tone::Normal)
    };
    let mut u = ui.new_child(UiBuilder::new().max_rect(r));
    if button(&mut u, label, tone, r.size()).clicked() {
        out.push(Action::Moves(Cmd::Guard(!g.on())));
    }
    y += TOUCH + 8.0;
    let text = if pin {
        tr("It locks the screen. Your PIN ends the guard.")
    } else {
        tr("Without a PIN anybody can end it on the screen. Set one in Lock.")
    };
    paragraph(ui, pos2(a.left(), y), a.width(), text, 13.0, MUTED);
}
