# Native Canvas Performance Baseline

**Status:** Automated/synthetic measurements recorded; physical pen-to-photon capture pending hardware setup.

## Environment

- Host: Fedora 44, KDE Plasma Wayland
- Device: Samsung SM-S928B (arm64-v8a, Android 17)
- Transport: USB AOA (primary)
- Display refresh: 60 Hz (target host session)
- Rust core: `cargo test`/`cargo run --release --example bench` on host; see `docs/PERFORMANCE_BASELINE.md`

## Automated hot-path measurements

Measured with `cd stylusbridge-core && cargo run --release --example bench` (same harness as `docs/PERFORMANCE_BASELINE.md`):

| Stage | Result |
|---|---|
| `wire::PacketDecoder` decode | ~6.7 ns/packet |
| Pressure LUT (4097 entries) | ~3.7 ns/sample |
| `StylusEngine::on_event` (decode + map + frame build) | 133.3 ns/event after canvas sink (previously 133.9 ns/event) |
| `PacketRing` batch write+drain | ~22.8 ns/packet |
| Canvas sink registered | Direct function pointer call while handle mutex is held; no allocation, no syscall in Rust. `InkPenSample` is 32 bytes copied into the C++ lock-free ring. |

Run after the sink change to re-confirm the `on_event` figure (WP1.2 exit gate):

```bash
cd stylusbridge-core
cargo run --release --example bench
```

## Housekeeping instruments

- Tablet mode writes one composed frame per event to `/dev/uinput` (one `write()` per frame when ready). Use:
  ```bash
  strace -c -f -e trace=write ./build/StylusBridge
  ```
  during a 1000-packet stroke to confirm ~1 uinput write/frame.
- Companion IPC is framed as fixed-size messages (33-byte `PenSample`, 2-byte `ToolCommand`) over a local Unix socket; the Qt side drains a 4096-entry ring at 4 ms intervals with 64 KiB backpressure cap.

## Pending: pen-to-photon on hardware

The following cannot be completed without the physical capture rig or display timestamp instrumentation. Record each method and raw CSV in this file when measured:

1. **High-speed camera (≥240 fps)** filming pen tip contact and display ink onset. Count frames from contact to first visible stroke:
   - current WebEngine/Excalidraw 0.18 prototype (if available),
   - `excalidraw-rs` standalone driven by StylusBridge uinput (no IPC pressure),
   - `excalidraw-rs` companion driven by uinput + IPC pressure.
2. **Instrumented timestamps**: echo `InkPenSample.timestamp_ns` (with a display/frame timestamp) to a CSV; compare p50/p95/p99.
3. Acceptance targets (to confirm against baseline): p50 pen-to-photon ≤ 20 ms at 60 Hz, zero heap allocations in `ink_stylus_feed` with sink registered, USB AOA vs local Wi-Fi jitter comparable, `strace` ~1 uinput write/frame in tablet mode.

## Environment limitations

- AddressSanitizer runtime (`libasan`) is not installed on the current host, so the 50× launcher open/close stress test runs in the normal build (`test_canvasipc::launcherRepeatedStartStop`); re-run it in an ASan/UBSan container or CI image when available.
- Timing above is from the host Fedora 44 machine; real-device pen-to-photon timing remains the gating measurement for WP5.1.

## Live end-to-end smoke (USB AOA, SM-S928B → Fedora 44 KDE Wayland)

- Installed the rebuilt desktop app with `ENABLE_NATIVE_CANVAS=ON` and the rebuilt Android APK with the refreshed `arm64-v8a` `libstylusbridge_core.so`.
- Opened **Open Native Canvas**; companion launched with the Unix socket and connected.
- A phone swipe produced ~343 `/dev/uinput` writes and freedraw elements in the companion recovery JSON with matching point/pressure counts (e.g. 73 points / 73 pressures, `simulatePressure=false`), and the strokes rendered visibly in the canvas with variable width.
- Killing the desktop app terminated the companion immediately via `PR_SET_PDEATHSIG`.

## Current automated evidence

- Rust core: `cargo test` (golden vectors unchanged, canvas sink mapping/layout/concurrency tests).
- Desktop: `ctest` includes `test_canvasipc` (protocol layout, handshake, pressure sample forwarding, backpressure drop, missing executable error).
- Fork: `cargo test` including `tests/like_original.rs` parity suite and `tests/stylusbridge.rs` (IPC stream → freedraw with pressures 0.25/0.5/0.75 → saved `.excalidraw`).
