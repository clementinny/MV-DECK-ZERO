//! The probe board behind the pages Logic and Flash.
//!
//! A thread holds its port while one of the two pages is open, and does the
//! slow work. When the pages are left it takes the target supply away and
//! closes the port; the board would do the same by itself after a second.
use crate::i18n::t as tr;
use mv_deck::flash::{self, Chip, Compared, Found};
use mv_deck::logic::{Capture, Decoded, Kind};
use mv_deck::probe::{Client, Event, Level, Sim, Status, Trigger, Why, DEPTH, PID, RATES, VID};
use std::io::{ErrorKind, Read, Write};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Between two looks for the board.
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// Seconds a slow capture may take.
const LONGEST: u32 = 2;

enum Ask {
    Supply(Level),
    Capture(u8, u32, Option<Trigger>),
    Stop,
    Identify,
    /// Twice, and compare.
    Read(u32),
    /// The example: the clip is on a chip, not on a circuit.
    Clip(bool),
}

/// Two readings of a chip, and what is in there.
#[derive(Clone, Debug)]
pub struct Reading {
    pub data: Vec<u8>,
    pub compared: Compared,
    pub found: Vec<Found>,
    pub used: f64,
}

enum Seen {
    /// The program's version, or `None`: the board is gone.
    Board(Option<[u8; 3]>),
    Trouble(String),
    State {
        status: Option<Status>,
        busy: bool,
        progress: Option<(u32, u32)>,
        second: bool,
    },
    Event(Event),
    Reading(Reading),
}

/// What the thread does with the bytes of either board.
struct Desk {
    client: Client,
    begun: Instant,
    first: Option<Vec<u8>>,
    size: u32,
    out: Sender<Seen>,
}

impl Desk {
    fn new(example: bool, out: Sender<Seen>) -> Self {
        let mut client = Client::default();
        client.example = example;
        Self {
            client,
            begun: Instant::now(),
            first: None,
            size: 0,
            out,
        }
    }

    fn ask(&mut self, a: Ask) {
        let c = &mut self.client;
        match a {
            Ask::Supply(l) => c.supply(l),
            Ask::Capture(rate, n, t) => c.capture(rate, n, t),
            Ask::Stop => {
                self.first = None;
                c.stop();
            }
            Ask::Identify => c.identify(),
            Ask::Read(n) => {
                self.first = None;
                self.size = n;
                c.read(n);
            }
            Ask::Clip(_) => {}
        }
    }

    fn outgoing(&mut self) -> Vec<u8> {
        let ms = self.begun.elapsed().as_millis() as u64;
        self.client.outgoing(ms)
    }

    /// False when nobody listens any more.
    fn incoming(&mut self, bytes: &[u8]) -> bool {
        let mut good = true;
        for e in self.client.push(bytes) {
            let seen = match e {
                Event::Hello(v) => Seen::Board(Some(v)),
                Event::Read(data) => match self.first.take() {
                    None => {
                        self.first = Some(data);
                        self.client.read(self.size);
                        continue;
                    }
                    Some(first) => Seen::Reading(Reading {
                        compared: flash::compare(&first, &data),
                        found: flash::inspect(&data),
                        used: flash::used(&data),
                        data,
                    }),
                },
                Event::No(_) | Event::Broken => {
                    self.first = None;
                    Seen::Event(e)
                }
                e => Seen::Event(e),
            };
            good &= self.out.send(seen).is_ok();
        }
        good && self.tell()
    }

    fn tell(&self) -> bool {
        let c = &self.client;
        let state = Seen::State {
            status: c.status,
            busy: c.busy(),
            progress: c.progress(),
            second: self.first.is_some(),
        };
        self.out.send(state).is_ok()
    }
}

/// The path of the board's port, if it is there.
fn find() -> Option<String> {
    let ports = serialport::available_ports().unwrap_or_default();
    let mine = |p: &serialport::SerialPortInfo| matches!(&p.port_type, serialport::SerialPortType::UsbPort(u) if (u.vid, u.pid) == (VID, PID));
    ports.into_iter().find(mine).map(|p| p.port_name)
}

/// Serve one board until it is gone or the pages are left. `Ok(false)`: left.
fn serve(
    port: &mut (impl Read + Write),
    asked: &Receiver<Ask>,
    desk: &mut Desk,
) -> std::io::Result<bool> {
    let mut buf = vec![0; 16 * 1024];
    loop {
        loop {
            match asked.try_recv() {
                Ok(a) => desk.ask(a),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    desk.client.stop();
                    desk.client.supply(Level::Off);
                    port.write_all(&desk.outgoing())?;
                    port.flush()?;
                    return Ok(false);
                }
            }
        }
        let out = desk.outgoing();
        if !out.is_empty() {
            port.write_all(&out)?;
        }
        match port.read(&mut buf) {
            Ok(0) => return Err(ErrorKind::BrokenPipe.into()),
            Ok(n) => {
                if !desk.incoming(&buf[..n]) {
                    return Ok(false);
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(e) => return Err(e),
        }
    }
}

fn real(asked: &Receiver<Ask>, out: &Sender<Seen>) {
    loop {
        if let Some(path) = find() {
            let opened = serialport::new(&path, 115_200)
                .timeout(Duration::from_millis(5))
                .open();
            let failed = match opened {
                Ok(mut port) => {
                    // The board speaks only while somebody holds the port.
                    let _ = port.write_data_terminal_ready(true);
                    match serve(&mut port, asked, &mut Desk::new(false, out.clone())) {
                        Ok(_) => return,
                        Err(_) => None,
                    }
                }
                Err(e) => Some(crate::tf!("Could not open {}: {}", path, e)),
            };
            let seen = failed.map_or(Seen::Board(None), Seen::Trouble);
            if out.send(seen).is_err() {
                return;
            }
        }
        // What was asked meanwhile was meant for a board.
        let next = Instant::now() + LOOK_EVERY;
        while Instant::now() < next {
            match asked.recv_timeout(Duration::from_millis(100)) {
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                _ => continue,
            }
        }
    }
}

fn practice(asked: &Receiver<Ask>, out: &Sender<Seen>) {
    let (mut sim, mut desk) = (Sim::default(), Desk::new(true, out.clone()));
    let mut last = Instant::now();
    loop {
        loop {
            match asked.try_recv() {
                Ok(Ask::Clip(on)) => sim.clip(on),
                Ok(a) => desk.ask(a),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        let now = desk.begun.elapsed().as_micros() as u64;
        let ms = last.elapsed().as_millis() as u64;
        last = Instant::now();
        let down = desk.outgoing();
        if !desk.incoming(&sim.step(&down, now, ms)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

struct Worker {
    /// `None` once it has to end.
    ask: Option<Sender<Ask>>,
    seen: Receiver<Seen>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.ask = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// What the person has to be told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    No(Why),
    /// Data was lost on the way.
    Broken,
    /// The board speaks another version than this program.
    Foreign,
    /// Nothing answered on the FLASH socket.
    Silent,
    Trouble(String),
}

impl Note {
    pub fn text(&self) -> &str {
        match self {
            Self::No(Why::HasVoltage) => tr("The circuit has a voltage of its own, so the board gives none."),
            Self::No(Why::NoVoltage) => tr("There is no voltage on VT. Connect the VT hook, or feed the chip."),
            Self::No(Why::TooHigh) => tr("The voltage is above 3.7 V. A flash chip would be damaged, so nothing was sent."),
            Self::No(Why::LowFirst) => tr("1.8 V comes first."),
            Self::No(Why::Overload) => tr("The circuit took too much current. The supply is off again. Look for a short circuit or a clip the wrong way round."),
            Self::No(Why::Busy) => tr("The board is still busy."),
            Self::No(Why::Invalid) => tr("The board cannot do that."),
            Self::Broken => tr("Data was lost on the way from the board. Try again, with another cable if it stays."),
            Self::Foreign => tr("The board's program does not fit this application. Install the program of the same version."),
            Self::Silent => tr("No chip answers. Look at the clip: the red wire belongs to the dot on the chip."),
            Self::Trouble(why) => why,
        }
    }
}

/// The part of a capture on the screen, in samples.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Window {
    pub from: f64,
    pub span: f64,
}

pub struct Probe {
    worker: Option<Worker>,
    pub example: bool,
    clip: bool,
    /// The program's version, once the board has spoken.
    pub board: Option<[u8; 3]>,
    pub status: Option<Status>,
    pub busy: bool,
    pub progress: Option<(u32, u32)>,
    /// The second of two readings runs.
    pub second: bool,
    pub note: Option<Note>,

    /// Index into [`RATES`].
    pub rate: usize,
    pub trigger: Option<Trigger>,
    /// Look for this only.
    pub only: Option<Kind>,
    pub capture: Option<Capture>,
    pub decoded: Vec<Decoded>,
    pub window: Window,

    pub chip: Option<Chip>,
    /// 3.3 V waits for a yes.
    pub ask_high: bool,
    pub reading: Option<Reading>,
}

impl Default for Probe {
    fn default() -> Self {
        Self {
            worker: None,
            example: false,
            clip: false,
            board: None,
            status: None,
            busy: false,
            progress: None,
            second: false,
            note: None,
            rate: 4,
            trigger: None,
            only: None,
            capture: None,
            decoded: Vec::new(),
            window: Window::default(),
            chip: None,
            ask_high: false,
            reading: None,
        }
    }
}

impl Probe {
    fn ask(&self, a: Ask) {
        if let Some(tx) = self.worker.as_ref().and_then(|w| w.ask.as_ref()) {
            let _ = tx.send(a);
        }
    }

    /// Called while one of the pages is open. `clip`: it is Flash.
    pub fn poll(&mut self, clip: bool) {
        if self.worker.is_none() {
            let (ask, asked) = channel();
            let (tell, seen) = channel();
            let example = self.example;
            let thread = std::thread::spawn(move || {
                if example {
                    practice(&asked, &tell);
                } else {
                    real(&asked, &tell);
                }
            });
            self.worker = Some(Worker {
                ask: Some(ask),
                seen,
                thread: Some(thread),
            });
            self.clip = false;
        }
        if self.clip != clip {
            self.clip = clip;
            // The two sockets carry the same lines: begin anew on each page.
            self.quiet();
            self.ask(Ask::Clip(clip));
        }
        let mut all = Vec::new();
        if let Some(w) = &self.worker {
            all.extend(w.seen.try_iter());
        }
        for s in all {
            self.take(s);
        }
    }

    fn take(&mut self, s: Seen) {
        match s {
            Seen::Board(v) => {
                self.board = v;
                if v.is_none() {
                    self.forget();
                } else if matches!(self.note, Some(Note::Trouble(_))) {
                    self.note = None;
                }
            }
            Seen::Trouble(why) => self.note = Some(Note::Trouble(why)),
            Seen::State {
                status,
                busy,
                progress,
                second,
            } => {
                self.status = status;
                (self.busy, self.progress) = (busy, progress);
                self.second = second;
            }
            Seen::Reading(r) => self.reading = Some(r),
            Seen::Event(e) => match e {
                Event::Captured(c) => self.show(c),
                Event::FlashId(id) => {
                    self.chip = Chip::new(id);
                    self.reading = None;
                    self.note = self.chip.is_none().then_some(Note::Silent);
                }
                Event::No(why) => self.note = Some(Note::No(why)),
                Event::Broken => self.note = Some(Note::Broken),
                Event::Foreign(_) => self.note = Some(Note::Foreign),
                Event::Hello(_) | Event::Read(_) => {}
            },
        }
    }

    /// The board is gone; what was captured or read stays.
    fn forget(&mut self) {
        self.board = None;
        self.status = None;
        (self.busy, self.progress, self.second) = (false, None, false);
        (self.ask_high, self.chip) = (false, None);
    }

    fn quiet(&mut self) {
        self.stop();
        self.ask(Ask::Supply(Level::Off));
        (self.note, self.chip, self.ask_high) = (None, None, false);
    }

    /// The pages are left.
    pub fn close(&mut self) {
        if self.worker.is_some() {
            self.worker = None;
            self.forget();
            self.note = None;
        }
    }

    pub fn show_example(&mut self, on: bool) {
        self.close();
        self.example = on;
        (self.capture, self.reading) = (None, None);
        self.decoded.clear();
    }

    pub fn vt(&self) -> u16 {
        self.status.map_or(0, |s| s.vt)
    }

    pub fn level(&self) -> Level {
        self.status.map_or(Level::Off, |s| s.supply)
    }

    // --- Logic

    /// Samples of the next capture.
    pub fn samples(&self) -> u32 {
        (RATES[self.rate] * LONGEST).min(DEPTH) / 4 * 4
    }

    pub fn start(&mut self) {
        self.note = None;
        self.ask(Ask::Capture(self.rate as u8, self.samples(), self.trigger));
        self.busy = true;
    }

    pub fn stop(&mut self) {
        self.ask(Ask::Stop);
    }

    /// The next line, and after the last none.
    pub fn next_trigger(&mut self) {
        self.trigger = match self.trigger {
            None => Some(Trigger {
                line: 0,
                rising: false,
            }),
            Some(Trigger { line: 7, .. }) => None,
            Some(t) => Some(Trigger {
                line: t.line + 1,
                ..t
            }),
        };
    }

    pub fn turn_edge(&mut self) {
        if let Some(t) = &mut self.trigger {
            t.rising = !t.rising;
        }
    }

    fn show(&mut self, c: Capture) {
        self.window = Window {
            from: 0.0,
            span: c.samples.len() as f64,
        };
        self.capture = Some(c);
        self.understand();
        // Open where something happens, not on a black comb.
        let marks = || self.decoded.iter().flat_map(|d| &d.marks);
        if let Some(first) = marks().map(|m| m.from).min() {
            let end = marks().map(|m| m.to).filter(|t| *t > first).min();
            let long = end.map_or(100, |e| e - first) as f64;
            self.window.span = (long * 40.0).min(self.window.span);
            self.move_to(first as f64 - self.window.span * 0.05);
        }
    }

    pub fn look_for(&mut self, only: Option<Kind>) {
        self.only = only;
        self.understand();
    }

    fn understand(&mut self) {
        let c = self.capture.as_ref();
        self.decoded = c.map_or_else(Vec::new, |c| mv_deck::logic::understand(c, self.only));
    }

    fn length(&self) -> f64 {
        self.capture
            .as_ref()
            .map_or(1.0, |c| c.samples.len().max(1) as f64)
    }

    fn move_to(&mut self, from: f64) {
        self.window.from = from.clamp(0.0, self.length() - self.window.span);
    }

    /// Positive: closer, around the middle.
    pub fn zoom(&mut self, by: i32) {
        let middle = self.window.from + self.window.span / 2.0;
        let span = self.window.span * 1.4f64.powi(-by);
        self.window.span = span.clamp(20.0f64.min(self.length()), self.length());
        self.move_to(middle - self.window.span / 2.0);
    }

    /// In thousandths of what is shown.
    pub fn slide(&mut self, by: i32) {
        self.move_to(self.window.from + self.window.span * f64::from(by) / 1000.0);
    }

    pub fn whole(&mut self) {
        self.window = Window {
            from: 0.0,
            span: self.length(),
        };
    }

    // --- Flash

    pub fn supply(&mut self, level: Level) {
        (self.note, self.ask_high) = (None, false);
        if level == Level::Off {
            self.chip = None;
        }
        self.ask(Ask::Supply(level));
    }

    pub fn identify(&mut self) {
        self.note = None;
        self.ask(Ask::Identify);
    }

    pub fn read(&mut self) {
        if let Some(n) = self.chip.and_then(Chip::bytes) {
            (self.note, self.reading) = (None, None);
            self.ask(Ask::Read(n));
            self.busy = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(p: &mut Probe, clip: bool, mut done: impl FnMut(&Probe) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(p) {
            assert!(Instant::now() < end, "{:?} {:?}", p.note, p.status);
            p.poll(clip);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_invented_circuit_is_captured_and_understood() {
        let mut p = Probe::default();
        p.show_example(true);
        wait(&mut p, false, |p| p.status.is_some());
        assert_eq!(p.vt(), 3_300);
        p.start();
        wait(&mut p, false, |p| p.capture.is_some());
        assert_eq!(p.decoded.len(), 3);
        let w = p.window;
        assert!(w.span < 3_000.0 && w.from < 400.0, "{w:?}");
        p.zoom(3);
        assert!(p.window.span < w.span / 2.5);
        p.slide(-1_000_000);
        assert_eq!(p.window.from, 0.0);
        p.slide(1_000_000_000);
        assert_eq!(p.window.from + p.window.span, p.length());
        p.whole();
        p.look_for(Some(Kind::Uart));
        assert_eq!(p.decoded.len(), 1);
        p.close();
        assert!(p.capture.is_some() && p.status.is_none());
    }

    #[test]
    fn the_invented_chip_is_fed_read_twice_and_searched() {
        let mut p = Probe::default();
        p.show_example(true);
        wait(&mut p, true, |p| p.status.is_some_and(|s| s.vt == 0));
        p.supply(Level::Low);
        wait(&mut p, true, |p| p.vt() == 1_800);
        p.identify();
        wait(&mut p, true, |p| p.note == Some(Note::Silent));
        p.supply(Level::High);
        wait(&mut p, true, |p| p.vt() == 3_300);
        p.identify();
        wait(&mut p, true, |p| p.chip.is_some());
        p.read();
        let mut second = false;
        wait(&mut p, true, |p| {
            second |= p.second;
            p.reading.is_some()
        });
        assert!(second);
        let r = p.reading.as_ref().unwrap();
        assert_eq!((r.compared, r.data.len()), (Compared::Same, 1 << 20));
        assert!(r.found.iter().any(|f| f.what == "SquashFS"));
        // Another page: the chip loses its supply.
        wait(&mut p, false, |p| p.level() == Level::Off);
        assert!(p.chip.is_none());
    }

    /// A serial port with the simulated board behind it, pulled out at will.
    struct Port {
        sim: Sim,
        begun: Instant,
        last: Instant,
        up: Vec<u8>,
        down: Vec<u8>,
        gone: std::sync::Arc<std::sync::atomic::AtomicBool>,
        seen: Sender<Level>,
    }

    impl Write for Port {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.down.extend_from_slice(b);
            Ok(b.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Read for Port {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.gone.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(ErrorKind::BrokenPipe.into());
            }
            std::thread::sleep(Duration::from_millis(2));
            let ms = self.last.elapsed().as_millis() as u64;
            self.last = Instant::now();
            let us = self.begun.elapsed().as_micros() as u64;
            let down = std::mem::take(&mut self.down);
            self.up.extend(self.sim.step(&down, us, ms));
            if self.up.is_empty() {
                return Err(ErrorKind::TimedOut.into());
            }
            let n = self.up.len().min(buf.len());
            buf[..n].copy_from_slice(&self.up[..n]);
            self.up.drain(..n);
            Ok(n)
        }
    }

    impl Drop for Port {
        /// What the board does with the last words of the computer.
        fn drop(&mut self) {
            let mut split = mv_deck::probe::Splitter::default();
            split.push(&self.down, |m| {
                if let Some(mv_deck::probe::Down::Supply(l)) = mv_deck::probe::Down::decode(m) {
                    let _ = self.seen.send(l);
                }
            });
        }
    }

    #[test]
    fn a_board_on_a_port_is_served_let_go_and_missed() {
        for pulled in [false, true] {
            let gone = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (tell_level, last_level) = channel();
            let mut sim = Sim::default();
            sim.clip(true);
            let mut port = Port {
                sim,
                begun: Instant::now(),
                last: Instant::now(),
                up: Vec::new(),
                down: Vec::new(),
                gone: gone.clone(),
                seen: tell_level,
            };
            let (ask, asked) = channel();
            let (tell, seen) = channel();
            let served = std::thread::spawn(move || {
                let mut desk = Desk::new(false, tell);
                serve(&mut port, &asked, &mut desk).map_err(|e| e.kind())
            });
            ask.send(Ask::Supply(Level::Low)).unwrap();
            let fed = |s: &Seen| matches!(s, Seen::State { status: Some(s), .. } if s.vt == 1_800);
            assert!(seen.iter().any(|s| fed(&s)));
            if pulled {
                gone.store(true, std::sync::atomic::Ordering::Relaxed);
                assert_eq!(served.join().unwrap(), Err(ErrorKind::BrokenPipe));
            } else {
                drop(ask);
                assert_eq!(served.join().unwrap(), Ok(false));
                assert_eq!(last_level.iter().last(), Some(Level::Off));
            }
        }
    }

    #[test]
    fn every_sample_count_can_be_asked_for() {
        let mut p = Probe::default();
        for rate in 0..RATES.len() {
            p.rate = rate;
            assert_eq!(
                mv_deck::probe::capture(rate as u8, p.samples(), None),
                Ok(())
            );
        }
        for line in 0..8 {
            p.next_trigger();
            assert_eq!(p.trigger.map(|t| t.line), Some(line));
        }
        p.turn_edge();
        assert!(p.trigger.unwrap().rising);
        p.next_trigger();
        assert_eq!(p.trigger, None);
    }
}
