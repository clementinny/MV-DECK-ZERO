//! The running lights: a WS2812B strip round the deck's edge.
//!
//! Its data leaves at GP17, a solder point on the back of the module, over a
//! wire to J154, and U55 makes 5 V of it. U54 switches the strip's 5 V; the
//! panel's expander opens it (LED_EN, see `main.rs`). PIO0 makes the bits,
//! beside the sound when that is built in.
//!
//! Untested on hardware: bench check B41.
use embassy_rp::peripherals::PIO0;
use embassy_rp::pio_programs::ws2812::{Grb, PioWs2812};
use embassy_time::{Duration, Instant, Ticker, Timer};
use mv_deck_protocol::lights::{closing, Picture, COUNT, FRAME_MS};
use smart_leds::RGB8;

pub type Strip = PioWs2812<'static, PIO0, 1, COUNT, Grb>;

/// From the switch opening to the first picture: the capacitors fill.
const RISE: Duration = Duration::from_millis(20);

pub async fn run(mut strip: Strip, s: &crate::Shared) {
    let colours = |p: &Picture| p.map(|[r, g, b]| RGB8 { r, g, b });
    loop {
        while !s.lights.get().on() {
            Timer::after_millis(50).await;
        }
        s.light_power.set(true);
        // The expander is written within one look at the keys.
        Timer::after(RISE).await;
        let mut ticker = Ticker::every(Duration::from_millis(FRAME_MS.into()));
        let begun = Instant::now();
        let mut last = [[0; 3]; COUNT];
        loop {
            let now = Instant::now();
            let mut lights = s.lights.get();
            lights.settle(now.as_micros(), s.heard.get());
            s.lights.set(lights);
            if !lights.on() {
                break;
            }
            let since = (now - begun).as_millis() as u32;
            last = lights.picture(now.as_millis() as u32, since);
            strip.write(&colours(&last)).await;
            ticker.next().await;
        }
        // They go out one after another, unless somebody wants them again.
        let end = Instant::now();
        while let Some(p) = closing(&last, end.elapsed().as_millis() as u32) {
            if s.lights.get().on() {
                break;
            }
            strip.write(&colours(&p)).await;
            ticker.next().await;
        }
        if s.lights.get().on() {
            continue;
        }
        // Dark first, then without power.
        strip.write(&colours(&[[0; 3]; COUNT])).await;
        s.light_power.set(false);
    }
}
