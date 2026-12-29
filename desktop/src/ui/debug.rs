//! Debug: an Arm Cortex-M processor on two wires. What it is, where it
//! stands, its registers and its memory. Nothing in the memory is changed.
use super::logic::{absent, head, key};
use super::widgets::{self, chip, eyebrow, paragraph, paragraph_strong, toggle, Tone};
use crate::i18n::t as tr;
use crate::model::{Action, ProbeCommand as Cmd};
use crate::probe::{Debug, Order, Probe, RAM, SHOWN};
use crate::theme::*;
use egui::{pos2, vec2, Align2, Color32, Rect, Ui, UiBuilder};
use mv_deck::cortex::{processor, State, PC, REGISTERS, SP};

fn state(s: State) -> (&'static str, Color32) {
    match s {
        State::Running => ("RUNNING", MINT),
        State::Halted => ("HALTED", AMBER),
        State::LockedUp => ("LOCKED UP", ORANGE),
    }
}

fn left_card(ui: &mut Ui, a: Rect, p: &Probe, out: &mut Vec<Cmd>) {
    let mut y = head(ui, a, p);
    let row = |k: usize, n: usize, line: f32| {
        let w = (a.width() - 6.0 * (n - 1) as f32) / n as f32;
        let top = a.bottom() - TOUCH - line * (TOUCH + 8.0);
        Rect::from_min_size(pos2(a.left() + k as f32 * (w + 6.0), top), vec2(w, TOUCH))
    };
    let mut act = |ui: &mut Ui, r: Rect, text: &str, tone: Tone, on: bool, o: Order| {
        if key(ui, r, text, tone, on) {
            out.push(Cmd::Debug(o));
        }
    };
    let Some(d) = &p.debug else {
        let text = tr("D0 goes to SWCLK, D1 to SWDIO, GND and VT to those of the circuit, and D2 to its reset if you can reach it. Never to anything joined to the mains. Stopping a processor stops what it controls, such as a motor or a heater.");
        let h = paragraph(ui, pos2(a.left(), y), a.width(), text, 15.0, MUTED);
        let r = Rect::from_min_size(pos2(a.left(), y), vec2(a.width(), h));
        widgets::announce(ui, r, "debug-hint", text);
        let there = p.status.is_some();
        act(
            ui,
            row(0, 1, 1.0),
            tr("Connect"),
            Tone::Primary,
            there,
            Order::Connect(false),
        );
        act(
            ui,
            row(0, 1, 0.0),
            tr("Connect in reset"),
            Tone::Normal,
            there,
            Order::Connect(true),
        );
        return;
    };
    let (word, color) = state(d.state);
    let r = chip(
        ui,
        pos2(a.left(), y),
        Align2::LEFT_TOP,
        tr(word),
        color,
        false,
    );
    widgets::announce(ui, r, "debug-state", tr(word));
    y += 32.0;
    let name = tr(d.target.name());
    let h = paragraph_strong(ui, pos2(a.left(), y), a.width(), name, 18.0, TEXT);
    let r = Rect::from_min_size(pos2(a.left(), y), vec2(a.width(), h));
    widgets::announce(ui, r, "debug-chip", name);
    y += h + 4.0;
    let mut more = vec![processor(d.target.cpuid)
        .unwrap_or(tr("Unknown processor"))
        .to_owned()];
    if let Some(kb) = d.target.chip.and_then(|c| c.kilobytes) {
        more.push(crate::tf!("{} KB of flash", kb));
    }
    paragraph(
        ui,
        pos2(a.left(), y),
        a.width(),
        &more.join(" · "),
        14.0,
        MUTED,
    );

    let on = !p.busy;
    let stands = d.state != State::Running;
    if stands {
        act(
            ui,
            row(0, 2, 2.0),
            tr("Go on running"),
            Tone::Primary,
            on,
            Order::Go,
        );
    } else {
        act(
            ui,
            row(0, 2, 2.0),
            tr("Halt"),
            Tone::Primary,
            on,
            Order::Halt,
        );
    }
    let one = on && d.state == State::Halted;
    act(
        ui,
        row(1, 2, 2.0),
        tr("One step"),
        Tone::Normal,
        one,
        Order::Step,
    );
    act(
        ui,
        row(0, 1, 1.0),
        tr("Restart and halt"),
        Tone::Normal,
        on,
        Order::Restart,
    );
    act(
        ui,
        row(0, 1, 0.0),
        tr("Disconnect"),
        Tone::Normal,
        on,
        Order::LetGo,
    );
}

fn registers(ui: &mut Ui, a: Rect, d: &Debug) -> f32 {
    eyebrow(ui, a.min, tr("REGISTERS"), MUTED);
    let y = a.top() + 20.0;
    let Some(all) = d.registers else {
        let text = tr("They can be read while the processor stands.");
        paragraph(ui, pos2(a.left(), y), a.width(), text, 14.0, FAINT);
        return y + 78.0;
    };
    let w = a.width() / 5.0;
    let mut said = String::new();
    for (k, (name, v)) in REGISTERS.iter().zip(all).enumerate() {
        let at = pos2(a.left() + (k % 5) as f32 * w, y + (k / 5) as f32 * 19.0);
        let special = k == PC || k == SP;
        let color = if special { AMBER } else { FAINT };
        let p = ui.painter();
        p.text(at, Align2::LEFT_TOP, name, strong(13.0), color);
        let value = format!("{v:08X}");
        p.text(
            at + vec2(38.0, 0.0),
            Align2::LEFT_TOP,
            &value,
            body(14.0),
            TEXT,
        );
        said += &format!("{name} {value} ");
    }
    let r = Rect::from_min_size(pos2(a.left(), y), vec2(a.width(), 76.0));
    widgets::announce(ui, r, "debug-registers", said.trim_end());
    y + 78.0
}

fn memory(ui: &mut Ui, a: Rect, y: f32, p: &Probe, d: &Debug) -> f32 {
    eyebrow(ui, pos2(a.left(), y), tr("MEMORY"), MUTED);
    let y = y + 20.0;
    let rows = SHOWN / 16;
    let line = 20.0;
    let shown = d.memory.as_ref().filter(|m| m.0 == p.at);
    let mark = d.registers.map(|r| [r[PC] & !1, r[SP]]);
    for k in 0..rows {
        let at = p.at.wrapping_add(k * 16);
        let top = y + k as f32 * line;
        let painter = ui.painter();
        painter.text(
            pos2(a.left(), top),
            Align2::LEFT_TOP,
            format!("{at:08X}"),
            body(14.0),
            FAINT,
        );
        let Some((_, data)) = shown else { continue };
        for (i, b) in data.iter().skip(k as usize * 16).take(16).enumerate() {
            let here = at.wrapping_add(i as u32);
            let marked = mark.is_some_and(|m| m.iter().any(|v| here.wrapping_sub(*v) < 2));
            let color = match b {
                _ if marked => AMBER,
                0 | 0xFF => FAINT,
                _ => TEXT,
            };
            let x = a.left() + 80.0 + i as f32 * 25.0 + if i > 7 { 8.0 } else { 0.0 };
            let hex = format!("{b:02X}");
            painter.text(pos2(x, top), Align2::LEFT_TOP, hex, body(14.0), color);
            let c = if (0x20..0x7F).contains(b) {
                char::from(*b)
            } else {
                '·'
            };
            let x = a.left() + 500.0 + i as f32 * 9.5;
            painter.text(pos2(x, top), Align2::LEFT_TOP, c, body(13.0), color);
        }
    }
    let h = rows as f32 * line;
    let r = Rect::from_min_size(pos2(a.left(), y), vec2(a.width(), h));
    let begin = shown.and_then(|m| m.1.get(..4)).map_or(String::new(), |b| {
        b.iter().map(|b| format!(" {b:02X}")).collect()
    });
    widgets::announce(ui, r, "debug-memory", &format!("0x{:08X}{begin}", p.at));
    y + h + 8.0
}

fn right_card(ui: &mut Ui, a: Rect, p: &Probe, d: &Debug, out: &mut Vec<Cmd>) {
    let y = registers(ui, a, d);
    let y = memory(ui, a, y, p, d);
    let w = (a.width() - 5.0 * 6.0) / 6.0;
    let cell = |k: usize, n: usize, y: f32| {
        let x = a.left() + k as f32 * (w + 6.0);
        Rect::from_min_size(pos2(x, y), vec2(w * n as f32 + 6.0 * (n - 1) as f32, TOUCH))
    };
    let program = p.program_at();
    let regs = d.registers;
    let places = [
        (tr("Program"), Some(program)),
        (tr("Data"), Some(RAM)),
        (tr("At PC"), regs.map(|r| r[PC])),
        (tr("At SP"), regs.map(|r| r[SP])),
    ];
    for (k, (name, at)) in places.into_iter().enumerate() {
        let r = cell(k, 1, y);
        let mut u = ui.new_child(UiBuilder::new().max_rect(r));
        if at.is_none() || p.busy {
            u.disable();
        }
        let there = at.is_some_and(|v| v & !15 == p.at);
        if toggle(&mut u, name, there, r.size()).clicked() {
            out.extend(at.map(Cmd::Show));
        }
    }
    for (k, text, name, to) in [
        (4, "‹", tr("Page back"), p.at.wrapping_sub(SHOWN)),
        (5, "›", tr("Page on"), p.at.wrapping_add(SHOWN)),
    ] {
        let r = cell(k, 1, y);
        let mut u = ui.new_child(UiBuilder::new().max_rect(r));
        if p.busy {
            u.disable();
        }
        let k = widgets::button(&mut u, text, Tone::Normal, r.size());
        widgets::name(&k, name);
        if k.clicked() {
            out.push(Cmd::Show(to));
        }
    }

    let low = a.bottom() - TOUCH;
    if p.busy {
        let (have, all) = p.progress.unwrap_or((0, 1));
        let part = have as f32 / all.max(1) as f32;
        let r = cell(0, 5, low);
        ui.painter().rect_filled(r, 0, CARD_HI);
        let done = Rect::from_min_size(r.min, vec2(r.width() * part, r.height()));
        ui.painter().rect_filled(done, 0, MINT.gamma_multiply(0.35));
        let text = crate::tf!("Reading: {} %", format!("{:.0}", part * 100.0));
        ui.painter()
            .text(r.center(), Align2::CENTER_CENTER, &text, strong(15.0), TEXT);
        widgets::announce(ui, r, "debug-progress", &text);
        if key(ui, cell(5, 1, low), tr("Stop"), Tone::Normal, true) {
            out.push(Cmd::Stop);
        }
        return;
    }
    if key(ui, cell(0, 1, low), "−", Tone::Normal, p.kilobytes > 1) {
        out.push(Cmd::Resize(false));
    }
    let size = match p.kilobytes {
        kb if kb >= 1_024 => format!("{} MB", kb / 1_024),
        kb => format!("{kb} KB"),
    };
    let r = cell(1, 1, low);
    ui.painter()
        .text(r.center(), Align2::CENTER_CENTER, &size, strong(16.0), TEXT);
    widgets::announce(ui, r, "debug-size", &size);
    if key(ui, cell(2, 1, low), "+", Tone::Normal, p.kilobytes < 4_096) {
        out.push(Cmd::Resize(true));
    }
    if p.dump.is_some() {
        if key(ui, cell(3, 1, low), tr("Again"), Tone::Normal, true) {
            out.push(Cmd::Dump);
        }
        if key(
            ui,
            cell(4, 2, low),
            tr("Save the program"),
            Tone::Primary,
            true,
        ) {
            out.push(Cmd::SaveDump);
        }
    } else if key(
        ui,
        cell(3, 3, low),
        tr("Read the program"),
        Tone::Primary,
        true,
    ) {
        out.push(Cmd::Dump);
    }
}

pub fn show(ui: &mut Ui, area: Rect, p: &Probe) -> Vec<Action> {
    let there = p.board.is_some() || p.example;
    if !there {
        return absent(ui, area, p);
    }
    let mut out = Vec::new();
    let left = Rect::from_min_size(area.min, vec2(290.0, area.height()));
    let right = Rect::from_min_max(pos2(left.right() + 10.0, area.top()), area.max);
    let a = widgets::card(ui, left);
    left_card(ui, a, p, &mut out);
    let b = widgets::card(ui, right);
    match &p.debug {
        Some(d) => right_card(ui, b, p, d, &mut out),
        None => {
            let text = tr("The registers and the memory appear here. The memory is only read: neither the program nor the data of the chip can be changed from here.");
            let r = Rect::from_center_size(b.center(), vec2(440.0, 80.0));
            paragraph(ui, r.min, r.width(), text, 16.0, FAINT);
            widgets::announce(ui, r, "debug-empty", text);
            let r = Rect::from_min_size(
                pos2(b.right() - 180.0, b.bottom() - TOUCH),
                vec2(180.0, TOUCH),
            );
            if p.example && key(ui, r, tr("End example"), Tone::Normal, true) {
                out.push(Cmd::Example(false));
            }
        }
    }
    out.into_iter().map(Action::Probe).collect()
}
