//! The probe board behind the pages Logic, Flash and Debug.
//!
//! A thread holds its port while one of these pages is open, and does the
//! slow work. When the pages are left it takes the target supply away and
//! closes the port; the board would do the same by itself after a second.
use crate::i18n::t as tr;
use mv_deck::cortex::{Session, State, Step, Target};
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
/// How often a running processor is asked whether it still runs.
const ASK_EVERY: Duration = Duration::from_millis(500);
/// Bytes of memory on the page.
pub const SHOWN: u32 = 128;
/// Where most chips have their data memory.
pub const RAM: u32 = 0x2000_0000;

/// Which page wants the board.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Logic,
    Flash,
    Debug,
}

/// What a debugger can be told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// With true, in reset, to stop it at its first instruction.
    Connect(bool),
    Halt,
    Go,
    Step,
    Restart,
    LetGo,
}

enum Ask {
    Supply(Level),
    Capture(u8, u32, Option<Trigger>),
    Stop,
    Identify,
    /// Twice, and compare.
    Read(u32),
    /// The example: the clip is on a chip, not on a circuit.
    Clip(bool),
    Order(Order),
    Show(u32),
    /// A part of the memory, for a file.
    Dump(u32, u32),
}

/// The chip on the debug wires, as last heard.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Debug {
    pub target: Target,
    pub state: State,
    pub registers: Option<[u32; 17]>,
    pub memory: Option<(u32, Vec<u8>)>,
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
    Debug(Option<Debug>),
    Dump(u32, Vec<u8>),
    Note(Note),
}

/// What the thread does with the bytes of either board.
struct Desk {
    client: Client,
    begun: Instant,
    first: Option<Vec<u8>>,
    size: u32,
    session: Option<Session>,
    /// Asked to connect this way, and no answer yet.
    connecting: bool,
    /// Waits for the session, and then runs.
    dump: Option<(u32, u32)>,
    dumping: Option<u32>,
    looked: Instant,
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
            session: None,
            connecting: false,
            dump: None,
            dumping: None,
            looked: Instant::now(),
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
                (self.dump, self.dumping) = (None, None);
                c.stop();
            }
            Ask::Identify => c.identify(),
            Ask::Read(n) => {
                self.first = None;
                self.size = n;
                c.read(n);
            }
            Ask::Clip(_) => {}
            Ask::Order(Order::Connect(reset)) => {
                self.connecting = reset;
                c.attach(reset);
            }
            Ask::Order(Order::LetGo) => {
                self.lose();
                self.client.let_go();
            }
            Ask::Order(o) => {
                if let Some(s) = &mut self.session {
                    match o {
                        Order::Halt => s.halt(),
                        Order::Go => s.go(),
                        Order::Step => s.one(),
                        _ => s.restart(),
                    }
                }
            }
            Ask::Show(at) => {
                if let Some(s) = &mut self.session {
                    s.show(at, SHOWN);
                }
            }
            Ask::Dump(from, bytes) => self.dump = Some((from, bytes)),
        }
        self.go_on();
    }

    fn lose(&mut self) {
        (self.session, self.dump, self.dumping) = (None, None, None);
        let _ = self.out.send(Seen::Debug(None));
    }

    /// Ask the chip the next thing, one after the other.
    fn go_on(&mut self) {
        let Some(s) = &mut self.session else { return };
        if self.dumping.is_some() {
            return;
        }
        if !s.busy() {
            if let Some((from, bytes)) = self.dump.take() {
                self.dumping = Some(from);
                self.client.read_memory(from, bytes);
                return;
            }
            if s.state == State::Running && self.looked.elapsed() >= ASK_EVERY {
                self.looked = Instant::now();
                s.look();
            }
        }
        match s.step() {
            Some(Step::Read { from, bytes }) => self.client.read_memory(from, bytes),
            Some(Step::Write { at, value }) => self.client.write_register(at, value),
            Some(Step::Free) => self.client.end_reset(),
            None => {}
        }
    }

    /// What the board says while a chip is on the debug wires. Returns what
    /// is left for the others.
    fn debugged(&mut self, e: Event) -> Option<Event> {
        if let Event::Target(port) = e {
            self.session = Some(Session::new(port, self.connecting));
            self.looked = Instant::now();
            return None;
        }
        let Some(s) = &mut self.session else {
            return Some(e);
        };
        match e {
            Event::Written => s.written(),
            Event::Memory(data) => match self.dumping.take() {
                Some(from) => {
                    let _ = self.out.send(Seen::Dump(from, data));
                }
                None => s.got(data),
            },
            Event::No(Why::Refused) => {
                let at = match self.dumping.take() {
                    Some(from) => Some(from),
                    None => {
                        s.failed();
                        s.refused.take()
                    }
                };
                if let Some(at) = at {
                    let _ = self.out.send(Seen::Note(Note::Refused(at)));
                }
            }
            Event::No(Why::Busy) => return Some(e),
            Event::No(_) | Event::Broken => {
                self.lose();
                self.client.let_go();
                return Some(e);
            }
            e => return Some(e),
        }
        if let Some(s) = &self.session {
            if !s.busy() {
                let _ = self.out.send(Seen::Debug(Some(Debug {
                    target: s.target.clone(),
                    state: s.state,
                    registers: s.registers,
                    memory: s.memory.clone(),
                })));
            }
        }
        None
    }

    fn outgoing(&mut self) -> Vec<u8> {
        let ms = self.begun.elapsed().as_millis() as u64;
        self.client.outgoing(ms)
    }

    /// False when nobody listens any more.
    fn incoming(&mut self, bytes: &[u8]) -> bool {
        let mut good = true;
        for e in self.client.push(bytes) {
            let Some(e) = self.debugged(e) else { continue };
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
        self.go_on();
        good && self.tell()
    }

    fn tell(&self) -> bool {
        let c = &self.client;
        let state = Seen::State {
            status: c.status,
            // The small questions to a processor are no work worth a word.
            busy: c.busy() && (self.session.is_none() || self.dumping.is_some()),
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
                    desk.client.let_go();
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
    /// The processor does not allow it at this address.
    Refused(u32),
    Trouble(String),
}

impl Note {
    pub fn text(&self) -> std::borrow::Cow<'_, str> {
        if let Self::Refused(at) = self {
            let at = format!("0x{at:08X}");
            return crate::tf!(
                "The chip refuses what is at {}. Its memory is protected, or there is nothing.",
                at
            )
            .into();
        }
        let text = match self {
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
            Self::No(Why::NoTarget) => tr("No processor answers on the debug wires. D0 goes to SWCLK, D1 to SWDIO, and GND and VT to its own. If its program switches these pins off, connect in reset."),
            Self::No(Why::Refused) | Self::Refused(_) => tr("The chip refuses that."),
            Self::Trouble(why) => why,
        };
        text.into()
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
    page: Page,
    /// The program's version, once the board has spoken.
    pub board: Option<[u8; 3]>,
    pub status: Option<Status>,
    pub busy: bool,
    pub progress: Option<(u32, u32)>,
    /// The second of two readings runs.
    pub second: bool,
    pub note: Option<Note>,
    /// Captures, and memories read, since the start.
    pub captures: u64,
    pub memories: u64,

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

    pub debug: Option<Debug>,
    /// The part of its memory on the page.
    pub at: u32,
    /// How much of the program to read, in KB, a power of two.
    pub kilobytes: u32,
    /// What was read of it, and from where.
    pub dump: Option<(u32, Vec<u8>)>,
}

impl Default for Probe {
    fn default() -> Self {
        Self {
            worker: None,
            example: false,
            page: Page::Logic,
            board: None,
            status: None,
            busy: false,
            progress: None,
            second: false,
            note: None,
            captures: 0,
            memories: 0,
            rate: 4,
            trigger: None,
            only: None,
            capture: None,
            decoded: Vec::new(),
            window: Window::default(),
            chip: None,
            ask_high: false,
            reading: None,
            debug: None,
            at: 0,
            kilobytes: 64,
            dump: None,
        }
    }
}

impl Probe {
    fn ask(&self, a: Ask) {
        if let Some(tx) = self.worker.as_ref().and_then(|w| w.ask.as_ref()) {
            let _ = tx.send(a);
        }
    }

    /// Called while one of the pages is open.
    pub fn poll(&mut self, page: Page) {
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
            self.page = Page::Logic;
        }
        if self.page != page {
            self.page = page;
            // The two sockets carry the same lines: begin anew on each page.
            self.quiet();
            self.ask(Ask::Clip(page == Page::Flash));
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
            Seen::Reading(r) => {
                self.memories += 1;
                self.reading = Some(r);
            }
            Seen::Note(n) => self.note = Some(n),
            Seen::Dump(from, data) => {
                self.memories += 1;
                self.dump = Some((from, data));
            }
            Seen::Debug(d) => {
                if let (None, Some(d)) = (&self.debug, &d) {
                    self.met(&d.target);
                }
                self.debug = d;
            }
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
                Event::Hello(_)
                | Event::Read(_)
                | Event::Target(_)
                | Event::Written
                | Event::Memory(_) => {}
            },
        }
    }

    /// The board is gone; what was captured or read stays.
    fn forget(&mut self) {
        self.board = None;
        self.status = None;
        (self.busy, self.progress, self.second) = (false, None, false);
        (self.ask_high, self.chip) = (false, None);
        self.debug = None;
    }

    fn quiet(&mut self) {
        self.stop();
        self.ask(Ask::Order(Order::LetGo));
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
        (self.capture, self.reading, self.dump) = (None, None, None);
        self.decoded.clear();
    }

    /// Something the person has to look at: the circuit, the clip or a cable.
    pub fn trouble(&self) -> bool {
        let said = matches!(
            self.note,
            Some(Note::Broken | Note::No(Why::Overload | Why::TooHigh))
        );
        let differ = |r: &Reading| r.compared != Compared::Same;
        self.worker.is_some() && (said || self.reading.as_ref().is_some_and(differ))
    }

    /// A chip's memory is being read, through a clip or hooks that must not
    /// be shaken. How far it is, 0 to 1.
    pub fn reading_part(&self) -> Option<f32> {
        if !self.busy || self.page == Page::Logic {
            return None;
        }
        let (have, all) = self.progress.unwrap_or((0, 1));
        let part = have as f32 / all.max(1) as f32;
        Some(match self.page {
            // Two readings are one work.
            Page::Flash => (part + f32::from(u8::from(self.second))) / 2.0,
            _ => part,
        })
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
        self.captures += 1;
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

    // --- Debug

    /// A chip was found: show its program, and offer to read all of it.
    fn met(&mut self, t: &Target) {
        self.dump = None;
        let kb = t.chip.and_then(|c| c.kilobytes).unwrap_or(64);
        self.kilobytes = kb.next_power_of_two().clamp(1, 4_096);
        self.show_at(self.program(t));
    }

    fn program(&self, t: &Target) -> u32 {
        t.chip.map_or(0, |c| c.flash)
    }

    pub fn order(&mut self, o: Order) {
        self.note = None;
        self.ask(Ask::Order(o));
        if matches!(o, Order::Step | Order::Halt | Order::Restart) {
            // What is shown may have changed.
            self.ask(Ask::Show(self.at));
        }
    }

    pub fn show_at(&mut self, at: u32) {
        self.note = None;
        self.at = at & !15;
        self.ask(Ask::Show(self.at));
    }

    /// Where the program begins, for the page.
    pub fn program_at(&self) -> u32 {
        self.debug.as_ref().map_or(0, |d| self.program(&d.target))
    }

    pub fn resize(&mut self, larger: bool) {
        let kb = self.kilobytes;
        self.kilobytes = if larger { kb * 2 } else { kb / 2 }.clamp(1, 4_096);
    }

    pub fn dump_program(&mut self) {
        (self.note, self.dump) = (None, None);
        self.ask(Ask::Dump(self.program_at(), self.kilobytes * 1_024));
        self.busy = true;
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

    fn wait(p: &mut Probe, page: Page, mut done: impl FnMut(&Probe) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(p) {
            assert!(Instant::now() < end, "{:?} {:?}", p.note, p.status);
            p.poll(page);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_invented_circuit_is_captured_and_understood() {
        let mut p = Probe::default();
        p.show_example(true);
        wait(&mut p, Page::Logic, |p| p.status.is_some());
        assert_eq!(p.vt(), 3_300);
        p.start();
        wait(&mut p, Page::Logic, |p| p.capture.is_some());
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
        wait(&mut p, Page::Flash, |p| p.status.is_some_and(|s| s.vt == 0));
        p.supply(Level::Low);
        wait(&mut p, Page::Flash, |p| p.vt() == 1_800);
        p.identify();
        wait(&mut p, Page::Flash, |p| p.note == Some(Note::Silent));
        p.supply(Level::High);
        wait(&mut p, Page::Flash, |p| p.vt() == 3_300);
        p.identify();
        wait(&mut p, Page::Flash, |p| p.chip.is_some());
        p.read();
        let mut second = false;
        wait(&mut p, Page::Flash, |p| {
            second |= p.second;
            p.reading.is_some()
        });
        assert!(second);
        let r = p.reading.as_ref().unwrap();
        assert_eq!((r.compared, r.data.len()), (Compared::Same, 1 << 20));
        assert!(r.found.iter().any(|f| f.what == "SquashFS"));
        // Another page: the chip loses its supply.
        wait(&mut p, Page::Logic, |p| p.level() == Level::Off);
        assert!(p.chip.is_none());
    }

    #[test]
    fn the_invented_processor_is_stopped_stepped_and_read() {
        use mv_deck::cortex::PC;
        const D: Page = Page::Debug;
        let mut p = Probe::default();
        p.show_example(true);
        wait(&mut p, D, |p| p.status.is_some());
        p.order(Order::Connect(false));
        wait(&mut p, D, |p| {
            p.debug.as_ref().is_some_and(|d| d.memory.is_some())
        });
        let d = p.debug.clone().unwrap();
        assert_eq!(d.target.name(), "STM32F103 or a copy");
        assert_eq!((d.state, p.kilobytes), (State::Running, 64));
        assert_eq!(d.memory.unwrap().0, 0x0800_0000);
        let pc = |p: &Probe| Some(p.debug.as_ref()?.registers?[PC]);
        p.order(Order::Halt);
        wait(&mut p, D, |p| pc(p) == Some(0x0800_0140));
        p.order(Order::Step);
        wait(&mut p, D, |p| pc(p) == Some(0x0800_0142));
        p.show_at(0x4000_0000 - 64);
        wait(&mut p, D, |p| matches!(p.note, Some(Note::Refused(_))));
        assert!(p.debug.is_some(), "one refusal does not end it");
        p.dump_program();
        wait(&mut p, D, |p| p.dump.is_some());
        let (from, data) = p.dump.clone().unwrap();
        assert_eq!((from, data.len()), (0x0800_0000, 64 * 1024));
        p.order(Order::Go);
        wait(&mut p, D, |p| {
            p.debug.as_ref().is_some_and(|d| d.state == State::Running)
        });
        p.order(Order::LetGo);
        wait(&mut p, D, |p| p.debug.is_none());
        // In reset it stops before its first instruction.
        p.order(Order::Connect(true));
        wait(&mut p, D, |p| pc(p) == Some(0x0800_0100));
        // The flash chip's page has no processor.
        wait(&mut p, Page::Flash, |p| p.debug.is_none());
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
