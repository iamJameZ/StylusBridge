# Native Canvas (`excalidraw-rs` companion)

StylusBridge can launch a native reference canvas built from a pinned fork of
[`Venom-a/excalidraw-rs`](https://github.com/Venom-a/excalidraw-rs). Pen input
continues to be injected system-wide through `/dev/uinput` (tablet mode); in
Canvas mode the Rust core additionally emits mapped `InkPenSample` callbacks
over a low-latency local Unix socket so the companion can draw with real
pressure, tilt, and eraser tool state without QtWebEngine or JavaScript.

## Upstream pin

- Repository: `https://github.com/Venom-a/excalidraw-rs`
- Pinned commit: `e523854482ce194644bed618f214ee82a2483775` (2026-12-29, version 1.8.0)
- Vendored location: `stylusbridge-desktop/third_party/excalidraw-rs`
- Pin record: `stylusbridge-desktop/third_party/excalidraw-rs/STYLUSBridge_PIN.txt`
- License: MIT (`LICENSE`); upstream third-party notices in `licenses/` are installed beside the package license. StylusBridge is AGPL-3.0-or-later.

This is a pinned vendored copy, not a floating branch. To update upstream:
review the new commit, re-run `cargo test` in the vendor tree (including
`tests/like_original.rs`), re-apply the fork patch inventory below, and update
the pin SHA in this document and in the roadmap.

### Fork patch inventory

All changes are intentionally small and localized:

| File | Purpose |
|---|---|
| `src/main.rs` | Parse `--stylusbridge <socket>`, skip AppImage `begin`/`fill_in_libraries`, skip single-instance lock and updater setup in companion mode; accept initial `.excalidraw` path; apply `STYLUSB_THEME=dark|light`; enable `StylusBridgeLink`. |
| `src/lib.rs` | Export `stylusbridge` module. |
| `src/app.rs` | Own `stylusbridge: Option<StylusBridgeLink>` and call `handle_input` from `raw_input_hook` before egui consumes the frame. |
| `src/stylusbridge.rs` | New module: non-blocking Unix-socket client, reconnecting with backoff, binary protocol parser, tool override/restore, OS pointer event filtering, pressure-aware `egui::Event::Touch` + pointer event injection, reconnect/lift cleanup. |
| `tests/stylusbridge.rs` | End-to-end smoke test: synthetic IPC stream produces a freedraw element with exact pressures, restores the previous tool, and writes a valid `.excalidraw` file. |

The upstream update module and AppImage helpers remain in the source tree for
the standalone parity tests, but the companion entry point never instantiates
`Updates` or calls the AppImage helpers; the StylusBridge process owns the
companion's lifecycle.

## Architecture

```
Android 22B PenPacket
  → stylusbridge-core (decode, geometry map, pressure LUT, StylusEngine)
      ├─ Tablet mode: /dev/uinput frame (system-wide pointer)
      └─ Canvas mode (canvas open): uinput suspended; InkPenSample callback only
           → CanvasIpc callback thread: bounded 4096-entry lock-free ring
           → Qt GUI timer drains ring → QLocalSocket (Little-endian frames)
           → excalidraw-rs companion (--stylusbridge <sock>)
           → reader thread wakes egui (request_repaint) on incoming bytes
           → StylusBridgeLink::handle_input: map pen onto canvas surface only,
             inject egui::Event::Touch{force} + PointerMoved/PointerButton
           → tiny-skia cached stroke rendering
```

### Exclusive Canvas input

While the native canvas is open, `Backend` calls
`ink_stylus_set_uinput_enabled(handle, false)`: the virtual tablet no longer
writes `/dev/uinput`, so the stylus does not move the system cursor or click
other applications. Samples go only to the companion over IPC, and synthetic
events are injected only when the mapped point is over the whiteboard surface
(not toolbars/panels). Closing the canvas, a companion exit/crash, or a failed
launch re-enables `/dev/uinput`, restores normal geometry, and releases the
pen so tablet mode resumes unchanged.

### Double-input rule

In Canvas mode the pen is exclusive to the whiteboard: `/dev/uinput` is
disabled while the companion is active, and the companion also filters
OS-origin `PointerMoved`, `PointerButton`, `Touch`, and `PointerGone` events
whose position falls on the canvas surface while the IPC link is active (so a
mouse cannot duplicate strokes; panels/home/dialogs and scroll/zoom remain
mouse-usable). A dedicated socket reader thread wakes the idle egui window with
`request_repaint()` when data arrives, so IPC is never stuck waiting for an
unrelated repaint.

### Coordinate mapping

`InkPenSample.x/y` are the **same 0..65535 absolute values** written to
`ABS_X`/`ABS_Y` in the uinput frame, not recomputed pixels. When Canvas mode is
active, `Backend::syncRustSettings()` sets both target screen and total desktop
to the selected monitor rect so the normalized range covers that monitor with
no multi-monitor offset. The companion maps the normalized values linearly
onto its current canvas drawable rect (`canvas.rect`), so every part of the
tablet surface reaches the drawing widget. OS pointer events on the canvas
surface are filtered while the IPC link is active so they cannot draw duplicate
strokes; toolbars and panels remain mouse-usable via egui layer hit-testing.

### Hover indicator

While the stylus is in proximity (hovering, not touching), `InkPenSample.hovering`
is set and the companion draws an indicator at the mapped canvas position
(`App::show_stylus_hover`). The ring uses the accent color for pen and orange for
eraser, and clears on touch-down, hover exit/lift, canvas disconnect, or when
the mapped point leaves the canvas surface.

Settings → **Hover Indicator** offers four designs (`Ring + dot`, `Ring`, `Dot`,
`Crosshair`) plus **Keep visible while writing** (keeps the indicator visible
during touch/drawing). Choices are stored in QSettings (`hoverStyle`,
`hoverAlwaysShow`) and sent live to the companion as `HoverConfig`:

| Message | Wire format | Direction |
|---|---|---|
| `HoverConfig` | `uint8 type = 4` + `uint8 style` (0–3) + `uint8 always` (0/1) | Qt → child |

### Tool bridging

- `InkPenSample.tool`: `1` = pen, `2` = eraser (Android eraser nib or pen button mapped to Eraser in StylusBridge settings).
- `ToolCommand` messages (`0` restore, `1` pen, `2` eraser) are emitted by the Qt side when a touching sample's tool changes and on lift.
- The companion overrides `app.tool` to `Tool::Draw` for pen and `Tool::Eraser` for eraser while touching, and restores the previously selected tool on lift (also if the socket disconnects mid-stroke). Mid-stroke pen↔eraser switches release the current gesture and start the new tool at the same position.

## Binary IPC protocol

Socket path: `QStandardPaths::runtimeLocation()/stylusbridge-canvas-<pid>.sock`
(passed to the companion as `--stylusbridge <path>`). All integers are
little-endian; fixed-size messages need no length prefix.

| Message | Wire format | Direction |
|---|---|---|
| `Hello` | `"SBCS"` + `uint16 version = 1` (6 bytes) | Qt → child |
| `PenSample` | `uint8 type = 1` + 32-byte `InkPenSample` | Qt → child |
| `ToolCommand` | `uint8 type = 2` + `uint8 tool` (0 restore, 1 pen, 2 eraser) | Qt → child |
| `Status` | `uint8 type = 3` + `uint8 code` (1 ready, 2 active, 3 error) | child → Qt |

`InkPenSample` is `#[repr(C)]`/C-compatible and `sizeof == 32`,
`offsetof(timestamp_ns) == 24`. Fields: `int32 x, y; float pressure; int32
tilt_x, tilt_y; uint8 tool, touching, button_pressed, hovering; uint64
timestamp_ns`. `hovering` is 1 while the stylus is in hover proximity (not
touching) and drives the on-canvas hover indicator ring at the mapped stylus
position (accent ring for pen, orange for eraser); touching or leaving
proximity clears it.

### Backpressure

The Rust callback runs while the core handle mutex is held and must never
block. It copies a sample into a 4096-slot ring and drops on overflow. The Qt
GUI thread drains at 4 ms intervals; if `QLocalSocket::bytesToWrite()` would
exceed 64 KiB, the remaining samples are dropped and counted
(`CanvasIpc::droppedSamples()`). A stalled companion therefore cannot stall
the 240 Hz stylus hot path or the uinput device.

## Build and run

```bash
cd stylusbridge-desktop
cmake -B build-canvas -DCMAKE_BUILD_TYPE=Release -DBUILD_TESTING=ON \
      -DENABLE_NATIVE_CANVAS=ON
cmake --build build-canvas -j
ctest --test-dir build-canvas --output-on-failure
```

`-DENABLE_NATIVE_CANVAS=ON` builds the vendored Rust companion in release mode
via CMake `ExternalProject_Add`, copies `excalidraw-rs` into the build directory
so `CanvasLauncher` finds it next to `StylusBridge`, installs it to
`libexec/stylusbridge/excalidraw-rs`, and installs MIT license/notices under
`share/doc/stylusbridge/licenses/`. The default is `OFF`; existing builds are
unaffected and the canvas button reports that the build lacks native canvas
support.

`CanvasLauncher` searches, in order:

1. `$STYLUSBridge_CANVAS_BINARY`
2. `<appdir>/excalidraw-rs` (build tree)
3. `<appdir>/../libexec/stylusbridge/excalidraw-rs` (installed `/usr/bin` or `~/.local/bin`)
4. `<appdir>/../lib/stylusbridge/excalidraw-rs`
5. `<appdir>/../third_party/excalidraw-rs/target/release/excalidraw-rs` (dev fallback)

Launch from the Qt sidebar **Open Native Canvas** (or call
`backend.toggleCanvas()` / `backend.openCanvasFile(path)`). The companion
receives `STYLUSB_COMPANION=1` and `STYLUSB_THEME=dark|light`; an initial
`.excalidraw` path is forwarded as the positional argument.

## Shutdown and failure ordering

Per `docs/PRODUCTION_SAFETY.md` §2/§4.3 and §11:

1. Unregister the C ABI canvas sink (`ink_stylus_set_canvas_sink(handle, nullptr, nullptr)`).
2. Stop producers (USB capture thread, Wi-Fi thread, Bluetooth server).
3. Join the watchdog; stop `CanvasLauncher` (disconnect socket → terminate child → kill fallback) and close `CanvasIpc`; remove the runtime socket file.
4. Free `InkStylus`.
5. Destroy UI mirrors.

If the companion binary is missing or crashes, tablet mode is unaffected and
the UI shows `canvasError`. On Linux the companion also sets `PR_SET_PDEATHSIG`
to `SIGTERM`, so it exits if the parent dies unexpectedly (no orphaned child).
If the Android transport drops while a stroke is in progress, `release_pen` /
watchdog lift emits a `touching = false` sample so the companion terminates the
gesture cleanly.

## Troubleshooting

| Symptom | Check |
|---|---|
| Button says build lacks native canvas support | Reconfigure with `-DENABLE_NATIVE_CANVAS=ON`. |
| "excalidraw-rs was not found" | Check install path `libexec/stylusbridge/` or set `$STYLUSBridge_CANVAS_BINARY`; dev fallback path requires `cargo build --release` in `third_party/excalidraw-rs`. |
| No pressure variation | Verify `backpressure` drops (`CanvasIpc::droppedSamples()`), ensure the sample is touching, and confirm `STYLUSB_THEME`/socket handshake; test with `cargo test --test stylusbridge` in the vendor tree. |
| Duplicate strokes / jitter | Confirm the companion is a Canvas-mode launch (`--stylusbridge`); OS pointer events inside `canvas.rect` should be filtered, UI panels still mouse-clickable. |
| Companion closes immediately | Run `third_party/excalidraw-rs/target/release/excalidraw-rs --stylusbridge /tmp/test.sock` manually and inspect stderr; verify `STYLUSB_COMPANION` behavior avoids single-instance lock. |
| Stuck eraser after lift | Check `ToolCommand` restore emission and reconnect lift handling in `StylusBridgeLink`; test `cargo test --test stylusbridge`. |

## Hardware acceptance and Path 2

- `docs/NATIVE_CANVAS_BASELINE.md` records the synthetic/automated baseline and the pending physical pen-to-photon capture procedure.
- Path 2 (unified Rust/egui desktop host bypassing uinput/IPC for the canvas) is **not started**. It remains gated on physical WP5.1 latency measurements and explicit sign-off; see the decision record in `docs/NATIVE_CANVAS_ROADMAP.md`.

### Known adaptation notes

- The roadmap suggests `QAbstractSocket::LowLatencyOption`; Qt 5.15's
  `QLocalSocket` does not provide that option. The implementation uses a 4 ms
  precise drain timer plus direct non-blocking `QLocalSocket::write()`/`flush()`
  on the GUI thread instead.
- Canvas mode maps the tablet to the selected monitor and the companion maps
  the resulting normalized coordinates to its canvas widget, achieving a 1:1
  tablet-to-drawable-area mapping without relying on Wayland window geometry.
