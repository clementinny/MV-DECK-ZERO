//! Flash: reads the memory of an SPI flash chip, twice, and says what is in
//! it. Nothing here writes to a chip.
use super::logic::{absent, head, key};
use super::widgets::{self, eyebrow, paragraph, paragraph_strong, Tone};
use crate::i18n::t as tr;
use crate::model::{Action, ProbeCommand as Cmd};
use crate::probe::Probe;
use crate::theme::*;
use egui::{pos2, vec2, Align2, Rect, Ui};
use mv_deck::flash::{blank, Compared};
use mv_deck::probe::{Level, FLASH_MOST, LEAST};

/// 4 MB, 512 KB.
fn size(bytes: u32) -> String {
    if bytes >= 1 << 20 {
        format!("{} MB", bytes >> 20)
    } else {
        format!("{} KB", bytes >> 10)
    }
}

/// The next sensible step.
fn next(p: &Probe) -> &'static str {
    let vt = p.vt();
    if p.busy {
        tr("Do not touch the clip while it reads.")
    } else if p.chip.is_some() {
        tr("Two readings that agree are worth more than one. The chip is never written.")
    } else if p.ask_high {
        tr("Most chips take 3.3 V, but one made for 1.8 V is destroyed by it. Read the number on the chip first. Give 3.3 V?")
    } else if vt > FLASH_MOST {
        tr("This circuit has more than a flash chip takes. Nothing will be sent.")
    } else if p.level() == Level::Off && vt < LEAST {
        tr("Put the clip on the chip, the red wire at its dot. The chip has no supply: if its board is switched off, the deck can give it one, beginning with the harmless 1.8 V.")
    } else {
        tr("The chip has its supply. Look for it.")
    }
}

fn left_card(ui: &mut Ui, a: Rect, p: &Probe, out: &mut Vec<Cmd>) {
    let mut y = head(ui, a, p);
    if let Some(c) = p.chip {
        let maker = c.maker().unwrap_or(tr("Unknown maker"));
        let bytes = c.bytes().map_or(tr("size not known").to_owned(), size);
        let text = format!("{maker} · {bytes}");
        let h = paragraph_strong(ui, pos2(a.left(), y), a.width(), &text, 20.0, TEXT);
        let r = Rect::from_min_size(pos2(a.left(), y), vec2(a.width(), h));
        widgets::announce(ui, r, "flash-chip", &text);
        y += h + 2.0;
        let id = c.id.map(|b| format!("{b:02X}")).join(" ");
        y += paragraph(ui, pos2(a.left(), y), a.width(), &id, 14.0, MUTED) + 8.0;
    }
    let text = next(p);
    let h = paragraph(ui, pos2(a.left(), y), a.width(), text, 15.0, MUTED);
    let r = Rect::from_min_size(pos2(a.left(), y), vec2(a.width(), h));
    widgets::announce(ui, r, "flash-next", text);

    // The keys stand at the bottom, always in the same places.
    let row = |k: usize, n: usize, line: f32| {
        let w = (a.width() - 6.0 * (n - 1) as f32) / n as f32;
        let top = a.bottom() - TOUCH - line * (TOUCH + 8.0);
        Rect::from_min_size(pos2(a.left() + k as f32 * (w + 6.0), top), vec2(w, TOUCH))
    };
    let level = p.level();
    let fed = (LEAST..=FLASH_MOST).contains(&p.vt());
    if p.busy {
        let (have, all) = p.progress.unwrap_or((0, 1));
        let part = have as f32 / all.max(1) as f32;
        let which = if p.second {
            tr("Second reading")
        } else {
            tr("First reading")
        };
        let text = format!("{which}: {:.0} %", part * 100.0);
        let r = row(0, 1, 1.0);
        ui.painter().rect_filled(r, 0, CARD_HI);
        let done = Rect::from_min_size(r.min, vec2(r.width() * part, r.height()));
        ui.painter().rect_filled(done, 0, MINT.gamma_multiply(0.35));
        ui.painter()
            .text(r.center(), Align2::CENTER_CENTER, &text, strong(15.0), TEXT);
        widgets::announce(ui, r, "flash-progress", &text);
        if key(ui, row(0, 1, 0.0), tr("Stop"), Tone::Normal, true) {
            out.push(Cmd::Stop);
        }
        return;
    }
    if p.ask_high {
        if key(
            ui,
            row(0, 1, 1.0),
            tr("Yes, give 3.3 V"),
            Tone::Primary,
            true,
        ) {
            out.push(Cmd::Supply(Level::High));
        }
        if key(ui, row(0, 1, 0.0), tr("No"), Tone::Normal, true) {
            out.push(Cmd::AskHigh(false));
        }
        return;
    }
    let known = p.chip.is_some_and(|c| c.bytes().is_some());
    if p.chip.is_some() {
        if key(
            ui,
            row(0, 1, 1.0),
            tr("Read it twice"),
            Tone::Primary,
            known,
        ) {
            out.push(Cmd::Read);
        }
    } else if key(
        ui,
        row(0, 1, 1.0),
        tr("Look for the chip"),
        Tone::Primary,
        fed,
    ) {
        out.push(Cmd::Identify);
    }
    let keys = if p.example { 3 } else { 2 };
    match level {
        Level::Off => {
            if key(ui, row(0, keys, 0.0), tr("Give 1.8 V"), Tone::Normal, !fed) {
                out.push(Cmd::Supply(Level::Low));
            }
        }
        _ => {
            if key(
                ui,
                row(0, keys, 0.0),
                tr("Cut the supply"),
                Tone::Normal,
                true,
            ) {
                out.push(Cmd::Supply(Level::Off));
            }
        }
    }
    let r = row(1, keys, 0.0);
    if key(ui, r, tr("Give 3.3 V"), Tone::Normal, level == Level::Low) {
        out.push(Cmd::AskHigh(true));
    }
    if p.example && key(ui, row(2, keys, 0.0), tr("End example"), Tone::Normal, true) {
        out.push(Cmd::Example(false));
    }
}

fn right_card(ui: &mut Ui, a: Rect, p: &Probe, out: &mut Vec<Cmd>) {
    eyebrow(ui, a.min, tr("WHAT IS IN IT"), MUTED);
    let mut y = a.top() + 24.0;
    let Some(r) = &p.reading else {
        let text = tr("Nothing has been read yet.");
        paragraph(ui, pos2(a.left(), y), a.width(), text, 15.0, FAINT);
        return;
    };
    let (text, color) = match r.compared {
        _ if blank(&r.data) => (
            tr("Every byte is the same. The chip is empty, or the clip lost it.").to_owned(),
            ORANGE,
        ),
        Compared::Same => (tr("Both readings are the same.").to_owned(), MINT),
        Compared::Differ { at, count } => (
            crate::tf!(
                "The readings differ in {} bytes, first at {}. Set the clip again and repeat.",
                count,
                format!("0x{at:X}")
            ),
            ORANGE,
        ),
    };
    let h = paragraph_strong(ui, pos2(a.left(), y), a.width(), &text, 17.0, color);
    let line = Rect::from_min_size(pos2(a.left(), y), vec2(a.width(), h));
    widgets::announce(ui, line, "flash-compared", &text);
    y += h + 4.0;
    let text = crate::tf!(
        "{} read, {} % of it in use",
        size(r.data.len() as u32),
        format!("{:.0}", r.used * 100.0)
    );
    y += paragraph(ui, pos2(a.left(), y), a.width(), &text, 14.0, MUTED) + 12.0;
    let room = ((a.bottom() - TOUCH - 34.0 - y) / 26.0).max(0.0) as usize;
    if r.found.is_empty() {
        let text = tr("Nothing known was recognised. The memory may be encrypted or packed.");
        paragraph(ui, pos2(a.left(), y), a.width(), text, 15.0, MUTED);
    }
    for f in r.found.iter().take(room) {
        let p = ui.painter();
        let at = format!("0x{:06X}", f.at);
        p.text(pos2(a.left(), y), Align2::LEFT_TOP, at, body(15.0), FAINT);
        let name = p.text(
            pos2(a.left() + 96.0, y),
            Align2::LEFT_TOP,
            tr(f.what),
            strong(15.0),
            TEXT,
        );
        if f.count > 1 {
            p.text(
                name.right_top() + vec2(8.0, 0.0),
                Align2::LEFT_TOP,
                format!("× {}", f.count),
                body(15.0),
                MUTED,
            );
        }
        y += 26.0;
    }
    if let Some(more) = r.found.len().checked_sub(room).filter(|n| *n > 0) {
        let text = crate::tf!("and {} more", more);
        paragraph(ui, pos2(a.left(), y), a.width(), &text, 14.0, FAINT);
    }
    let r = Rect::from_min_max(pos2(a.left(), a.bottom() - TOUCH), a.max);
    if key(ui, r, tr("Save the memory"), Tone::Primary, true) {
        out.push(Cmd::SaveFlash);
    }
}

pub fn show(ui: &mut Ui, area: Rect, p: &Probe) -> Vec<Action> {
    let there = p.board.is_some() || p.example;
    if !there && p.reading.is_none() {
        return absent(ui, area, p);
    }
    let mut out = Vec::new();
    let w = (area.width() - 10.0) / 2.0;
    let left = Rect::from_min_size(area.min, vec2(w, area.height()));
    let right = left.translate(vec2(w + 10.0, 0.0));
    let a = widgets::card(ui, left);
    if there {
        left_card(ui, a, p, &mut out);
    } else {
        head(ui, a, p);
    }
    let b = widgets::card(ui, right);
    right_card(ui, b, p, &mut out);
    out.into_iter().map(Action::Probe).collect()
}
