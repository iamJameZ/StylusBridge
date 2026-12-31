# Performance baseline (WP0)

**Date:** 2026-12-31
**Status:** Rust core microbenchmarks and shared golden vectors are committed. Hardware-dependent baselines (strace on a live `/dev/uinput`, Perfetto on the target tablet) still need to be captured on the target devices.

## Environment

- Linux 7.2.10-200.fc44.x86_64, 8 CPUs
- Intel(R) Core(TM) i7-6700HQ @ 2.60 GHz
- `rustc 1.101.0 (4fe83d837 2026-12-22)`

## Rust core hot-path microbenchmarks

Run with:

```bash
cd stylusbridge-core
cargo run --release --example bench
```

Single-threaded, release build (`lto = "thin"`, `opt-level = 3`), 1,000,000 operations per row (ring row is 20,000 batches of 256 packets):

| Path | ns / op | Throughput |
|---|---:|---:|
| `wire::PacketDecoder::feed` (22-byte event) | 6.7 | 149.9 Mops/s |
| `pressure::PressureLut::evaluate` (O(1) LUT lookup) | 3.7 | 272.9 Mops/s |
| `geometry::Geometry::map` (keep-proportions, multi-monitor) | 20.6 | 48.6 Mops/s |
| `stylus::StylusEngine::on_event` (frame build only) | 133.9 | 7.5 Mops/s |
| `ring::PacketRing` batch write + drain | 22.8 | — |

`StylusEngine::on_event` includes geometry mapping, pressure lookup, tilt transform, and building the complete `input_event` frame; the uinput `write()` syscall is not included. At 240 Hz this leaves ~7.5 M events/s of headroom on one core.

## Structural baseline (from source)

These are the costs the Rust hot path replaces, verified by reading the C++/Kotlin code and existing tests:

- **Desktop uinput writes per frame:** `virtualstylus.cpp` calls `send_uinput_event()` once per axis/key/sync, so an ordinary frame takes ~8 `write()` syscalls and a tool swap / pen lift up to ~18. The Rust core packs the whole frame and issues **1** `write()` per frame.
- **Desktop per-event heap churn:** the C++ path allocates/frees a 1032-byte `Error` per event; the Rust path has no per-event heap allocation.
- **Android per-sample work:** the Kotlin path computes tilt trig per sample, takes two monitors, and copies packets through `PacketRingBuffer`; the native path does tilt math, packing, and the drop-oldest-move ring in Rust with one JNI call per `MotionEvent`.
- **Pressure evaluation:** C++ evaluates the Fritsch–Carlson cubic Hermite formula per event; Rust uses a 4097-entry LUT built only when the curve changes (3.7 ns lookup above).

## Golden vectors

Fixtures live in `stylusbridge-core/tests/fixtures/` and are loaded by all three test suites:

| Fixture | Contents | Consumers |
|---|---|---|
| `wire.txt` | 22-byte `PenPacket` encode/decode (negative tilt, bounds), heartbeat, tablet-size | `stylusbridge-core/tests/golden_vectors.rs`, `stylusbridge-desktop/tests/test_golden.cpp` |
| `pressure.txt` | Serialized curves for linear/soft/firm/sliders + 4097 LUT outputs per curve | Rust and C++ golden tests |
| `tilt.txt` | Sampled `(tiltBits, orientationBits) -> (x, y)` from the Kotlin `StylusTilt` formula | Rust and Kotlin golden tests |
| `crypto.txt` | HMAC-SHA256 handshake v2 proofs + discovery question/answer | Rust, C++, and Kotlin golden tests |

Reproduce:

```bash
cd stylusbridge-core && cargo test

cd stylusbridge-desktop && \
  cmake -B build -DCMAKE_BUILD_TYPE=Release -DBUILD_TESTING=ON && \
  cmake --build build -j && ctest --test-dir build --output-on-failure

cd stylusbridge-android && ./gradlew test
```

## Still to capture on hardware (WP0 exit gate)

1. **Desktop:** `strace -c -f -e trace=write ./build/StylusBridge` while drawing a known stroke over USB, Wi-Fi, and Bluetooth; target is ~1 `write()` per frame to `/dev/uinput` (vs 8–10 before). Also record per-1000-packet p50/p99 inter-frame interval.
2. **Android:** Perfetto trace of `onTouch` / native `onMotionEvent` duration, monitor contention, and GC during a 240 Hz stylus stroke on the target tablet.
3. **Allocation profile:** `heaptrack ./build/StylusBridge` or `perf record -g` to confirm zero hot-path allocations.
