use std::hint::black_box;
use std::time::Instant;

use stylusbridge_core::geometry::{Geometry, Rect};
use stylusbridge_core::pressure::{PressureCurve, PressureLut};
use stylusbridge_core::ring::PacketRing;
use stylusbridge_core::stylus::StylusEngine;
use stylusbridge_core::wire::{PacketDecoder, PenEvent, PenPacket};

fn bench(name: &str, iterations: u64, mut f: impl FnMut()) {
    let start = Instant::now();
    for _ in 0..iterations {
        f();
    }
    let elapsed = start.elapsed();
    let ns = elapsed.as_nanos() as f64 / iterations as f64;
    let mops = iterations as f64 / elapsed.as_secs_f64() / 1e6;
    println!("{name:<36} {ns:>9.1} ns/op {mops:>9.1} Mops/s");
}

fn main() {
    const N: u64 = 1_000_000;

    let packet = PenPacket {
        tool_type: 2,
        action: 2,
        x: 1234,
        y: 5678,
        pressure: 2048,
        tilt_x: -30,
        tilt_y: 45,
    };
    let raw = packet.to_bytes();
    let mut decoder = PacketDecoder::new();
    bench("wire::PacketDecoder::feed", N, || {
        decoder.feed(black_box(&raw), |d| {
            black_box(d);
        });
    });

    let lut = PressureLut::from_curve(&PressureCurve::soft());
    let mut i = 0i32;
    bench("pressure::PressureLut::evaluate", N, || {
        i = (i + 7) % 4097;
        black_box(lut.evaluate(black_box(i)));
    });

    let mut geometry = Geometry::default();
    geometry.set_total_desktop(Rect { x: 0, y: 0, width: 1920, height: 1080 });
    geometry.set_target_screen(Rect { x: 0, y: 0, width: 1920, height: 1080 });
    geometry.set_input_resolution(32767, 32767);
    geometry.set_tablet_size(2560, 1600);
    geometry.set_keep_proportions(true);
    let mut x = 0i32;
    bench("geometry::Geometry::map", N, || {
        x = (x + 97) % 32767;
        black_box(geometry.map(black_box(x), black_box(x / 2)));
    });

    let mut engine = StylusEngine::new();
    engine.set_ready(true);
    engine.set_target_screen(Rect { x: 0, y: 0, width: 1920, height: 1080 });
    engine.set_total_desktop(Rect { x: 0, y: 0, width: 1920, height: 1080 });
    engine.set_input_resolution(32767, 32767);
    let down = PenEvent { tool_type: 2, action: 0, pressure: 0.5, x: 16383, y: 16383, tilt_x: 10, tilt_y: -20 };
    engine.on_event(&down);
    let event = PenEvent { tool_type: 2, action: 2, pressure: 0.75, x: 1000, y: 2000, tilt_x: 10, tilt_y: -20 };
    bench("stylus::StylusEngine::on_event", N, || {
        black_box(engine.on_event(black_box(&event)));
    });

    let ring = PacketRing::<256>::new();
    let mut out = [0u8; 256 * 22];
    const BATCH: usize = 256;
    const BATCHES: u64 = 20_000;
    let start = Instant::now();
    for _ in 0..BATCHES {
        for _ in 0..BATCH {
            ring.write(black_box(packet));
        }
        black_box(ring.drain(black_box(&mut out)));
    }
    let ns = start.elapsed().as_nanos() as f64 / (BATCHES * BATCH as u64) as f64;
    println!("{:<36} {ns:>9.1} ns/packet", "ring::PacketRing batch write+drain");
}
