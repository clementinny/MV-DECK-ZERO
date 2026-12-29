//! MV-DECK ZERO probe board, RP2040-Zero (U10) on MVZ-PROBE A1.
//!
//! One USB serial port that carries `mv_deck_protocol::probe`. It captures
//! eight lines at up to 25 million samples a second into its memory, and it
//! reads SPI flash chips. **It never writes or erases one**: the only
//! commands it knows are 0xAB, 0x9F, 0x03 and 0x13.
//!
//! It also debugs Arm Cortex-M chips over two wires. Their memory is only
//! read; `swd::allowed` lists the debug registers that can be written.
//!
//! What may be done to the circuit is decided by `probe::Guard`, asked every
//! 5 ms beside whatever else runs. When the computer falls silent for a
//! second, the job ends, every line listens and the target supply is off.
//! A panic or a stalled program ends in the watchdog's reset, which leaves
//! the pins in the same state.
//!
//! Untested on hardware. See docs/firmware.md for the bench checklist.
#![no_std]
#![no_main]

use core::cell::Cell;

use embassy_executor::Spawner;
use embassy_futures::join::{join, join4};
use embassy_futures::select::{select, Either};
use embassy_rp::adc::{self, Adc, Channel as AdcChannel};
use embassy_rp::bind_interrupts;
use embassy_rp::dma::{self, Channel};
use embassy_rp::gpio::{Flex, Level as Pin, Output, Pull};
use embassy_rp::peripherals::{
    DMA_CH0, DMA_CH1, PIN_0, PIN_1, PIN_2, PIN_3, PIN_4, PIN_5, PIN_6, PIN_7, PIO0, SPI0, USB,
};
use embassy_rp::pio::{self, Pio, ShiftConfig, ShiftDirection};
use embassy_rp::spi::{self, Spi};
use embassy_rp::usb::{self, Driver};
use embassy_rp::watchdog::Watchdog;
use embassy_rp::Peri;
use embassy_time::{Duration, Instant, Ticker, Timer};
use embassy_usb::class::cdc_acm::{self, CdcAcmClass};
use embassy_usb::Builder;
use fixed::traits::ToFixed;
use mv_deck_panel_logic::probe::{capture as program, Start};
use mv_deck_protocol::probe::{
    self, flash_line, swd_line, Down, Guard, Job, Level, Splitter, Status, Trigger, Up, Why, DATA,
    DEPTH, RATES, WIRE,
};
use mv_deck_protocol::swd::{Swd, Wire};
use mv_deck_protocol::update::crc32;
use panic_halt as _;
use static_cell::ConstStaticCell;

bind_interrupts!(struct Irqs {
    USBCTRL_IRQ => usb::InterruptHandler<USB>;
    ADC_IRQ_FIFO => adc::InterruptHandler;
    PIO0_IRQ_0 => pio::InterruptHandler<PIO0>;
    DMA_IRQ_0 => dma::InterruptHandler<DMA_CH0>, dma::InterruptHandler<DMA_CH1>;
});

/// The version in `Cargo.toml`.
const FIRMWARE: [u8; 3] = mv_deck_protocol::update::version(env!("CARGO_PKG_VERSION"));
/// Tells the computer what a program file is.
static MARK: &str = concat!("mv-deck-probe firmware ", env!("CARGO_PKG_VERSION"), "\0");

/// Slow enough for a clip on 33 cm of cable.
const SPI_HZ: u32 = 8_000_000;
/// Read from the chip at once, while the block before is sent.
const BLOCK: usize = 17 * DATA;
/// Half a clock of the debug wires, in cycles of 8 ns: about 1 MHz with what
/// the program itself takes.
const HALF_CLOCK: u32 = 40;

static SAMPLES: ConstStaticCell<[u32; DEPTH as usize / 4]> =
    ConstStaticCell::new([0; DEPTH as usize / 4]);
static BLOCKS: ConstStaticCell<[[u8; BLOCK]; 2]> = ConstStaticCell::new([[0; BLOCK]; 2]);

/// The module's side of the eight lines.
struct Lines {
    d0: Peri<'static, PIN_0>,
    d1: Peri<'static, PIN_1>,
    d2: Peri<'static, PIN_2>,
    d3: Peri<'static, PIN_3>,
    d4: Peri<'static, PIN_4>,
    d5: Peri<'static, PIN_5>,
    d6: Peri<'static, PIN_6>,
    d7: Peri<'static, PIN_7>,
    /// Which way each translator works. Low listens.
    dirs: [Output<'static>; probe::LINES],
    pio: Peri<'static, PIO0>,
    spi: Peri<'static, SPI0>,
    dma0: Peri<'static, DMA_CH0>,
    dma1: Peri<'static, DMA_CH1>,
}

/// Shared between the futures of the single executor.
#[derive(Default)]
struct Shared {
    guard: Cell<Guard>,
    /// Measured on VT, mV.
    vt: Cell<u16>,
    job: Cell<Job>,
    /// What to do next.
    asked: Cell<Option<Down>>,
    stop: Cell<bool>,
    no: Cell<Option<Why>>,
    hello: Cell<bool>,
    /// The computer wants to replace this program.
    leave: Cell<bool>,
}

impl Shared {
    fn guarded<T>(&self, f: impl FnOnce(&mut Guard) -> T) -> T {
        let mut g = self.guard.get();
        let out = f(&mut g);
        self.guard.set(g);
        out
    }

    async fn stopped(&self) {
        while !self.stop.get() {
            Timer::after_micros(500).await;
        }
    }
}

type Tx = cdc_acm::Sender<'static, Driver<'static, USB>>;

/// The computer is gone, or it does not want the rest.
struct Ended;

struct Link<'a> {
    tx: Tx,
    shared: &'a Shared,
}

impl Link<'_> {
    async fn say(&mut self, up: Up<'_>) -> Result<(), Ended> {
        let mut wire = [0; WIRE];
        let n = up.encode(&mut wire);
        for chunk in wire[..n].chunks(64) {
            self.write(chunk).await?;
        }
        if n.is_multiple_of(64) {
            self.write(&[]).await?;
        }
        Ok(())
    }

    /// A computer that takes nothing must not keep the board from stopping.
    async fn write(&mut self, packet: &[u8]) -> Result<(), Ended> {
        match select(self.tx.write_packet(packet), self.shared.stopped()).await {
            Either::First(Ok(())) => Ok(()),
            _ => Err(Ended),
        }
    }
}

fn millis(from: Instant) -> u64 {
    from.elapsed().as_millis()
}

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    // Used here, so that the linker keeps it.
    core::hint::black_box(MARK);
    let p = embassy_rp::init(Default::default());
    // First of all: no supply, and every line listens.
    let mut supply = Output::new(p.PIN_27, Pin::Low);
    let mut high = Output::new(p.PIN_28, Pin::Low);
    let dirs = [
        Output::new(p.PIN_8, Pin::Low),
        Output::new(p.PIN_9, Pin::Low),
        Output::new(p.PIN_10, Pin::Low),
        Output::new(p.PIN_11, Pin::Low),
        Output::new(p.PIN_12, Pin::Low),
        Output::new(p.PIN_13, Pin::Low),
        Output::new(p.PIN_14, Pin::Low),
        Output::new(p.PIN_15, Pin::Low),
    ];
    let mut watchdog = Watchdog::new(p.WATCHDOG);
    watchdog.start(Duration::from_millis(1_000));

    let mut config = embassy_usb::Config::new(probe::VID, probe::PID);
    config.manufacturer = Some("MV-DECK ZERO");
    config.product = Some("Probe board");
    config.max_power = 100;
    config.max_packet_size_0 = 64;
    config.composite_with_iads = true;
    config.device_class = 0xEF;
    config.device_sub_class = 0x02;
    config.device_protocol = 0x01;
    static CONFIG: ConstStaticCell<[u8; 128]> = ConstStaticCell::new([0; 128]);
    static BOS: ConstStaticCell<[u8; 64]> = ConstStaticCell::new([0; 64]);
    static CONTROL: ConstStaticCell<[u8; 64]> = ConstStaticCell::new([0; 64]);
    static CDC: static_cell::StaticCell<cdc_acm::State<'static>> = static_cell::StaticCell::new();
    let mut builder = Builder::new(
        Driver::new(p.USB, Irqs),
        config,
        CONFIG.take(),
        BOS.take(),
        &mut [],
        CONTROL.take(),
    );
    let class = CdcAcmClass::new(&mut builder, CDC.init(cdc_acm::State::new()), 64);
    let mut usb = builder.build();
    let (tx, mut rx) = class.split();

    let shared = Shared::default();
    let s = &shared;

    // The rules, beside everything else.
    let mut adc = Adc::new(p.ADC, Irqs, adc::Config::default());
    let mut half = AdcChannel::new_pin(p.PIN_26, Pull::None);
    let rules = async {
        let mut ticker = Ticker::every(Duration::from_millis(5));
        loop {
            ticker.next().await;
            watchdog.feed(Duration::from_millis(1_000));
            let mut sum = 0;
            let mut good = 0;
            for _ in 0..4 {
                if let Ok(v) = adc.read(&mut half).await {
                    sum += u32::from(v);
                    good += 1;
                }
            }
            // GP26 sees half of VT, and 4095 is 3.3 V. Without a measurement
            // nothing is allowed: 0 mV is too low for every job.
            let mv = (sum * 6_600).checked_div(good * 4_095).unwrap_or(0);
            let now = Instant::now().as_micros();
            s.vt.set(mv as u16);
            if let Some(why) = s.guarded(|g| g.tick(mv as u16, now)) {
                s.no.set(Some(why));
                s.stop.set(true);
            }
            if s.guard.get().alone(now) {
                s.stop.set(true);
            }
            let level = s.guard.get().level();
            high.set_level((level == Level::High).into());
            supply.set_level((level != Level::Off).into());
        }
    };

    let reader = async {
        let mut split = Splitter::default();
        let mut buf = [0; 64];
        loop {
            rx.wait_connection().await;
            let Ok(n) = rx.read_packet(&mut buf).await else {
                continue;
            };
            split.push(&buf[..n], |m| {
                let Some(d) = Down::decode(m) else { return };
                let now = Instant::now().as_micros();
                s.guarded(|g| g.heard(now));
                match d {
                    Down::Hello => s.hello.set(true),
                    Down::Alive => {}
                    Down::Loader => s.leave.set(true),
                    Down::Stop => s.stop.set(true),
                    Down::Supply(l) => {
                        if let Err(why) = s.guarded(|g| g.supply(l, s.vt.get(), now)) {
                            s.no.set(Some(why));
                        }
                    }
                    d if s.job.get() == Job::Idle && s.asked.get().is_none() => {
                        s.stop.set(false);
                        s.asked.set(Some(d));
                    }
                    _ => s.no.set(Some(Why::Busy)),
                }
            });
        }
    };

    let mut lines = Lines {
        d0: p.PIN_0,
        d1: p.PIN_1,
        d2: p.PIN_2,
        d3: p.PIN_3,
        d4: p.PIN_4,
        d5: p.PIN_5,
        d6: p.PIN_6,
        d7: p.PIN_7,
        dirs,
        pio: p.PIO0,
        spi: p.SPI0,
        dma0: p.DMA_CH0,
        dma1: p.DMA_CH1,
    };
    let mut link = Link { tx, shared: s };
    let samples = SAMPLES.take();
    let blocks = BLOCKS.take();
    let worker = async {
        let mut told = Instant::now();
        loop {
            link.tx.wait_connection().await;
            if s.leave.get() {
                Timer::after_millis(50).await;
                embassy_rp::rom_data::reset_to_usb_boot(0, 0);
            }
            if let Some(d) = s.asked.take() {
                let done = match d {
                    Down::Capture {
                        rate,
                        samples: n,
                        trigger,
                    } => capture(&mut lines, &mut link, samples, rate, n, trigger).await,
                    Down::FlashId => identify(&mut lines, &mut link).await,
                    Down::FlashRead { from, bytes } => {
                        read(&mut lines, &mut link, blocks, from, bytes).await
                    }
                    Down::DebugBegin { reset } => {
                        debug(&mut lines, &mut link, &mut told, reset).await
                    }
                    Down::DebugRead { .. } | Down::DebugWrite { .. } | Down::DebugFree => {
                        Err(Why::NoTarget)
                    }
                    _ => Ok(()),
                };
                lines.release();
                s.job.set(Job::Idle);
                if let Err(why) = done {
                    s.no.set(Some(why));
                }
            }
            chores(&mut link, &mut told).await;
            Timer::after_millis(1).await;
        }
    };

    join4(usb.run(), rules, reader, worker).await;
}

fn status(s: &Shared) -> Status {
    Status {
        vt: s.vt.get(),
        supply: s.guard.get().level(),
        job: s.job.get(),
    }
}

/// What is said between the jobs.
async fn chores(link: &mut Link<'_>, told: &mut Instant) {
    let s = link.shared;
    // From here on nothing is cut short.
    s.stop.set(false);
    if s.hello.take() {
        let hello = Up::Hello {
            version: probe::VERSION,
            firmware: FIRMWARE,
        };
        let _ = link.say(hello).await;
    }
    if let Some(why) = s.no.take() {
        let _ = link.say(Up::No(why)).await;
    }
    if millis(*told) >= 100 {
        *told = Instant::now();
        let _ = link.say(Up::Status(status(s))).await;
    }
}

impl Lines {
    /// Every line listens again.
    fn release(&mut self) {
        for d in &mut self.dirs {
            d.set_low();
        }
    }
}

/// Fill the memory, then send it. An `Err` is told to the computer.
async fn capture(
    l: &mut Lines,
    link: &mut Link<'_>,
    memory: &mut [u32],
    rate: u8,
    samples: u32,
    trigger: Option<Trigger>,
) -> Result<(), Why> {
    let s = link.shared;
    probe::capture(rate, samples, trigger)?;
    Guard::listen(s.vt.get())?;
    s.job.set(Job::Capturing);
    // Tells that it waits, before the wait begins.
    if link.say(Up::Status(status(s))).await.is_err() {
        return Ok(());
    }
    let words = &mut memory[..samples as usize / 4];
    {
        let Pio {
            mut common,
            mut sm0,
            ..
        } = Pio::new(l.pio.reborrow(), Irqs);
        let mut pins = [
            common.make_pio_pin(l.d0.reborrow()),
            common.make_pio_pin(l.d1.reborrow()),
            common.make_pio_pin(l.d2.reborrow()),
            common.make_pio_pin(l.d3.reborrow()),
            common.make_pio_pin(l.d4.reborrow()),
            common.make_pio_pin(l.d5.reborrow()),
            common.make_pio_pin(l.d6.reborrow()),
            common.make_pio_pin(l.d7.reborrow()),
        ];
        for p in &mut pins {
            p.set_pull(Pull::None);
        }
        let [a, b, c, d, e, f, g, h] = &pins;
        let all = [a, b, c, d, e, f, g, h];
        sm0.set_pin_dirs(pio::Direction::In, &all);
        let start = trigger.map_or(Start::Now, |t| {
            if t.rising {
                Start::Rising
            } else {
                Start::Falling
            }
        });
        let loaded = common.load_program(&program(start));
        let mut config = pio::Config::default();
        config.use_program(&loaded, &[]);
        config.set_in_pins(&all);
        if let Some(t) = trigger {
            config.set_jmp_pin(all[usize::from(t.line)]);
        }
        config.clock_divider =
            (embassy_rp::clocks::clk_sys_freq() / RATES[usize::from(rate)]).to_fixed();
        config.shift_in = ShiftConfig {
            threshold: 32,
            direction: ShiftDirection::Right,
            auto_fill: true,
        };
        sm0.set_config(&config);
        let mut channel = Channel::new(l.dma0.reborrow(), Irqs);
        sm0.set_enable(true);
        let full = {
            let (rx, tx) = sm0.rx_tx();
            // The channel is ready before the program gets its word.
            let filling = rx.dma_pull(&mut channel, words, false);
            tx.push(0);
            matches!(select(filling, s.stopped()).await, Either::First(()))
        };
        sm0.set_enable(false);
        if !full {
            return Ok(());
        }
    }
    s.job.set(Job::Sending);
    let mut crc = 0;
    let mut from = 0;
    for part in words.chunks(DATA / 4) {
        let mut bytes = [0; DATA];
        for (b, w) in bytes.chunks_mut(4).zip(part) {
            b.copy_from_slice(&w.to_le_bytes());
        }
        let bytes = &bytes[..part.len() * 4];
        crc = crc32(crc, bytes);
        if link.say(Up::Data { from, bytes }).await.is_err() {
            return Ok(());
        }
        from += bytes.len() as u32;
    }
    let _ = link.say(Up::Done { bytes: from, crc }).await;
    Ok(())
}

/// The FLASH socket, driven by this board as long as this lives.
struct Chip<'a> {
    spi: Spi<'a, SPI0, spi::Async>,
    cs: Output<'a>,
    /// Write protect and hold rest high.
    _high: [Output<'a>; 2],
}

impl<'a> Chip<'a> {
    fn new(l: &'a mut Lines) -> Self {
        // The translator must stop driving a line before the module begins,
        // and the pull holds the line's level in between.
        let mut drive = |line: usize| l.dirs[line].set_high();
        let mut quiet = |pin: &mut Flex<'_>, line: usize| {
            pin.set_pull(Pull::Up);
            pin.set_as_input();
            drive(line);
            pin.set_high();
            pin.set_as_output();
        };
        let mut cs = Flex::new(l.d1.reborrow());
        quiet(&mut cs, flash_line::CS);
        let mut wp = Flex::new(l.d4.reborrow());
        quiet(&mut wp, flash_line::WP);
        let mut hold = Flex::new(l.d5.reborrow());
        quiet(&mut hold, flash_line::HOLD);
        drop((cs, wp, hold));
        let cs = Output::new(l.d1.reborrow(), Pin::High);
        let _high = [
            Output::new(l.d4.reborrow(), Pin::High),
            Output::new(l.d5.reborrow(), Pin::High),
        ];
        // With CS high these two may do anything for a moment.
        l.dirs[flash_line::CLK].set_high();
        l.dirs[flash_line::MOSI].set_high();
        let mut config = spi::Config::default();
        config.frequency = SPI_HZ;
        let spi = Spi::new(
            l.spi.reborrow(),
            l.d2.reborrow(),
            l.d3.reborrow(),
            l.d0.reborrow(),
            l.dma0.reborrow(),
            l.dma1.reborrow(),
            Irqs,
            config,
        );
        Self { spi, cs, _high }
    }

    /// Wake a chip that sleeps. Changes nothing in its memory.
    async fn wake(&mut self) {
        Timer::after_micros(20).await;
        self.cs.set_low();
        let _ = self.spi.write(&[0xAB]).await;
        self.cs.set_high();
        Timer::after_micros(50).await;
    }
}

async fn identify(l: &mut Lines, link: &mut Link<'_>) -> Result<(), Why> {
    Guard::drive(link.shared.vt.get())?;
    let mut id = [0; 3];
    {
        let mut chip = Chip::new(l);
        chip.wake().await;
        chip.cs.set_low();
        let _ = chip.spi.write(&[0x9F]).await;
        let _ = chip.spi.read(&mut id).await;
        chip.cs.set_high();
    }
    l.release();
    let _ = link.say(Up::FlashId(id)).await;
    Ok(())
}

/// Read one part of the chip. The next block is read while one is sent.
async fn read(
    l: &mut Lines,
    link: &mut Link<'_>,
    blocks: &mut [[u8; BLOCK]; 2],
    from: u32,
    bytes: u32,
) -> Result<(), Why> {
    let s = link.shared;
    Guard::drive(s.vt.get())?;
    if bytes == 0 || from.checked_add(bytes).is_none() {
        return Err(Why::Invalid);
    }
    s.job.set(Job::Sending);
    let [mut now, mut next] = {
        let [a, b] = blocks;
        [a, b]
    };
    let mut chip = Chip::new(l);
    chip.wake().await;
    let (command, n) = probe::read_command(from);
    chip.cs.set_low();
    let _ = chip.spi.write(&command[..n]).await;
    let size = |done: u32| (bytes - done).min(BLOCK as u32) as usize;
    let (mut sent, mut crc) = (0, 0);
    let mut have = size(0);
    let _ = chip.spi.read(&mut now[..have]).await;
    let mut fetched = have as u32;
    let mut good = true;
    while have > 0 && good {
        let more = size(fetched);
        let fill = async {
            if more > 0 {
                let _ = chip.spi.read(&mut next[..more]).await;
            }
        };
        let send = async {
            for (k, part) in now[..have].chunks(DATA).enumerate() {
                crc = crc32(crc, part);
                let from = sent + (k * DATA) as u32;
                if link.say(Up::Data { from, bytes: part }).await.is_err() {
                    return false;
                }
            }
            true
        };
        good = join(fill, send).await.1;
        sent += have as u32;
        fetched += more as u32;
        have = more;
        core::mem::swap(&mut now, &mut next);
    }
    chip.cs.set_high();
    drop(chip);
    l.release();
    if good {
        let _ = link.say(Up::Done { bytes, crc }).await;
    }
    Ok(())
}

/// The debug wires on the PROBE socket. Before the module takes a line, its
/// translator stops driving it, and the other way round.
struct Wires<'a> {
    clock: Flex<'a>,
    data: Flex<'a>,
    reset: Flex<'a>,
    dirs: &'a mut [Output<'static>; probe::LINES],
}

impl<'a> Wires<'a> {
    fn new(l: &'a mut Lines) -> Self {
        let mut w = Self {
            clock: Flex::new(l.d0.reborrow()),
            data: Flex::new(l.d1.reborrow()),
            reset: Flex::new(l.d2.reborrow()),
            dirs: &mut l.dirs,
        };
        w.clock.set_pull(Pull::Up);
        w.data.set_pull(Pull::Up);
        w.reset.set_pull(Pull::Down);
        w.clock.set_as_input();
        w.dirs[swd_line::CLOCK].set_high();
        w.clock.set_high();
        w.clock.set_as_output();
        w
    }

    fn wait() {
        cortex_m::asm::delay(HALF_CLOCK);
    }
}

impl Wire for Wires<'_> {
    fn put(&mut self, high: bool) {
        self.data.set_level(high.into());
        self.clock.set_low();
        Self::wait();
        self.clock.set_high();
        Self::wait();
    }

    fn get(&mut self) -> bool {
        self.clock.set_low();
        Self::wait();
        let high = self.data.is_high();
        self.clock.set_high();
        Self::wait();
        high
    }

    fn drive(&mut self, on: bool) {
        if on {
            self.dirs[swd_line::DATA].set_high();
            self.data.set_high();
            self.data.set_as_output();
        } else {
            self.data.set_as_input();
            self.dirs[swd_line::DATA].set_low();
        }
    }

    /// Pulled low or let go, never driven high: the chip has its own pull-up.
    fn reset(&mut self, on: bool) {
        if on {
            self.dirs[swd_line::RESET].set_high();
            self.reset.set_low();
            self.reset.set_as_output();
        } else {
            self.reset.set_as_input();
            self.dirs[swd_line::RESET].set_low();
        }
    }
}

/// Serve the chip on the debug wires until the computer has done with it, is
/// gone, or wants something else. The wires stay taken in between, because a
/// line that wobbles is a clock to the chip.
async fn debug(
    l: &mut Lines,
    link: &mut Link<'_>,
    told: &mut Instant,
    reset: bool,
) -> Result<(), Why> {
    let s = link.shared;
    Guard::listen(s.vt.get())?;
    let mut chip = Swd::new(Wires::new(l));
    let mut next = Some(Down::DebugBegin { reset });
    loop {
        let done = match next.take() {
            Some(Down::DebugBegin { reset }) => match chip.begin(reset) {
                Ok([port, access]) => {
                    let _ = link.say(Up::Target { port, access }).await;
                    Ok(())
                }
                Err(f) => {
                    chip.end();
                    return Err(f.into());
                }
            },
            Some(Down::DebugFree) => {
                chip.wire.reset(false);
                let _ = link.say(Up::Written).await;
                Ok(())
            }
            Some(Down::DebugWrite { at, value }) => match chip.write(at, value) {
                Ok(()) => {
                    let _ = link.say(Up::Written).await;
                    Ok(())
                }
                Err(f) => Err(f.into()),
            },
            Some(Down::DebugRead { from, bytes }) => {
                s.job.set(Job::Sending);
                let done = memory(&mut chip, link, from, bytes).await;
                s.job.set(Job::Idle);
                done
            }
            Some(Down::DebugEnd) => break,
            Some(other) => {
                // Another job: this one ends first.
                s.asked.set(Some(other));
                break;
            }
            None => Ok(()),
        };
        if let Err(why) = done {
            s.no.set(Some(why));
        }
        let now = Instant::now().as_micros();
        if s.guard.get().alone(now) || s.leave.get() {
            break;
        }
        // Without a voltage there is no chip any more.
        if Guard::listen(s.vt.get()).is_err() {
            chip.end();
            return Err(Why::NoVoltage);
        }
        chores(link, told).await;
        next = s.asked.take();
        if next.is_none() {
            Timer::after_micros(200).await;
        }
    }
    chip.end();
    Ok(())
}

async fn memory(
    chip: &mut Swd<Wires<'_>>,
    link: &mut Link<'_>,
    from: u32,
    bytes: u32,
) -> Result<(), Why> {
    probe::debug_read(from, bytes)?;
    let (mut sent, mut crc) = (0, 0);
    while sent < bytes {
        let mut words = [0; DATA / 4];
        let n = ((bytes - sent) as usize / 4).min(words.len());
        chip.read(from + sent, &mut words[..n])?;
        let mut part = [0; DATA];
        for (b, w) in part.chunks_mut(4).zip(&words[..n]) {
            b.copy_from_slice(&w.to_le_bytes());
        }
        let part = &part[..n * 4];
        crc = crc32(crc, part);
        let up = Up::Data {
            from: sent,
            bytes: part,
        };
        if link.say(up).await.is_err() {
            return Ok(());
        }
        sent += part.len() as u32;
    }
    let _ = link.say(Up::Done { bytes, crc }).await;
    Ok(())
}
