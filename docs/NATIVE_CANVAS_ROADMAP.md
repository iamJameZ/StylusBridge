# Roadmap: Native Excalidraw Canvas in StylusBridge Desktop

**Status:** Implemented (automated suites green); hardware latency/packaging VM acceptance pending (WP0.1, WP2.4 ASan stress, WP4.2 clean VM, WP5.1/WP5.2 hardware matrix)
**Date:** 2027-01-01
**Decision:** Companion native process using a pinned/forked [`Venom-a/excalidraw-rs`](https://github.com/Venom-a/excalidraw-rs), driven by StylusBridge's Rust core via a low-latency local IPC pressure/eraser bridge. Pen input continues to be injected system-wide through `/dev/uinput`; no QtWebEngine, no browser, no JS/React on the drawing path.

---

## 1. Decision record & architecture

### 1.1 Why this path

| Consideration | Finding |
|---|---|
| Latency priority | StylusBridge hot path is already `StylusEngine::on_event` ≈ 134 ns + **1 `write()`** to `/dev/uinput` (`docs/PERFORMANCE_BASELINE.md:23-40`). WebEngine/Excalidraw 0.18 adds Chromium input pipeline → JS `PointerEvent` → React commit → `getStroke()` over all stroke points (`packages/element/src/shape.ts:1408-1428`) → Canvas2D → paint, costing an estimated 10–30 ms on top of the physical floor. |
| `excalidraw-rs` | Native Rust port: `eframe`/`egui 0.38` + `tiny-skia` + `glow` on Linux; 74 Rust files (~1.5 MB); MIT; ~10 MB installer / ~16 MB AppImage; offline; regular `.excalidraw` files; element textures cached per zoom (`src/canvas.rs:3-4`); golden parity suite `tests/like_original.rs` against the web app. |
| License | `excalidraw-rs` is MIT, compatible with StylusBridge's AGPL-3.0-or-later. Ship MIT notice and `licenses/` attributions in CPack. |
| Upstream risk | Created 2026-12-25, v1.8.0 by 2026-12-29, ~287 stars / 27 forks, 1 open issue, single maintainer, unofficial. **Pin a commit and fork; never float on `main`.** |
| Critical gap | Pressure is read only from `egui::Event::Touch { force, .. }` (`src/canvas.rs:1775-1782`, `:986-988`, `:1507-1516`). There is no XInput2/tablet-pressure path. StylusBridge must supply `force` via IPC or patch the fork. |

### 1.2 Target data flow

```
Android (22B PenPacket over AOA / TCP / RFCOMM)
        │
        ▼
stylusbridge-core: wire::PacketDecoder → geometry::map → pressure::PressureLut
        │                                    (ink_stylus_feed)
        ├──────────────────────────────┬───────────────────────────────────┐
        │ Tablet mode (system-wide)    │ Canvas mode (native whiteboard)   │
        ▼                              ▼                                   │
 /dev/uinput                    InkPenSampleCb                             │
 → kernel/libinput              → QLocalSocket (LowLatencyOption)           │
 → compositor → any app         → excalidraw-rs fork (--stylusbridge <sock>)│
                                → egui::Event::Touch{force} + tool commands │
                                → tiny-skia cached GPU textures             │
```

### 1.3 Double-input rule (must hold in Canvas mode)

The uinput device is a system-wide pointer. If both uinput and IPC drive the canvas, strokes duplicate and jitter. **In Canvas mode the forked `excalidraw-rs` ignores OS pointer events inside the canvas widget** and consumes IPC samples exclusively; OS pointer events still drive its toolbars/panels. Tablet mode is unchanged when the canvas is closed or IPC is disconnected.

### 1.4 Non-goals

- No QtWebEngine / embedded Chromium / React host (kept only as a documented contingency in §9).
- No port of the StylusBridge Qt/QML desktop UI to egui (that would be "Path 2", only reconsidered if Phase 5 latency fails the acceptance gate).
- No live collaboration, share links, or cloud features (`excalidraw-rs` intentionally omits them).
- No changes to the 22-byte wire protocol or Wi-Fi handshake v2; InkBridge 1.1.x interop is preserved.

---

## 2. Progress tracker

Update the **Status** column as work lands (`[ ]` → `[~]` → `[x]`). Exit gates are mandatory before starting dependent phases.

| Phase | WP | Work package | Status | Exit gate |
|---|---|---|---|---|
| 0 | 0.1 | Latency measurement harness on target hardware | `[~]` | Synthetic hot-path baseline + procedure documented in `docs/NATIVE_CANVAS_BASELINE.md`; physical pen-to-photon capture pending |
| 0 | 0.2 | Pin & fork `excalidraw-rs` at a fixed commit | `[x]` | Vendored pinned `e5238544`; updater/single-instance bypassed in companion mode; `cargo test` incl. `like_original` green |
| 0 | 0.3 | Native standalone smoke test of fork | `[~]` | Release binary builds; Wayland standalone smoke pending manual check (coordinate overlay test used for uinput path) |
| 1 | 1.1 | `InkPenSample` C ABI in `stylusbridge-core` | `[x]` | Header synced; 32-byte layout + null/idempotence tested |
| 1 | 1.2 | Non-blocking sample sink hook in `ink_stylus_feed` | `[x]` | Direct function pointer callback inside handle mutex; no allocation/syscall; golden vectors unchanged |
| 1 | 1.3 | Rust unit + concurrency tests for sink | `[x]` | `cargo test` green incl. concurrent register/feed stress |
| 2 | 2.1 | Binary IPC protocol + `QLocalServer` transport | `[x]` | Explicit LE wire format; `test_canvasipc` exact bytes/counts verified |
| 2 | 2.2 | `CanvasLauncher` (`QProcess` lifecycle) | `[x]` | Launch/terminate/kill fallback, error reporting; no orphan on Qt shutdown |
| 2 | 2.3 | `Backend` properties + `Main.qml` Canvas button + geometry override | `[x]` | Canvas button + error label; selected-screen geometry override + restore on exit |
| 2 | 2.4 | Shutdown ordering & failure handling | `[~]` | Mandatory teardown ordering implemented + unit tests; ASan 50× open/close stress pending |
| 3 | 3.1 | Fork IPC listener + `egui::Event::Touch{force}` injection | `[x]` | Real pressure mapping (force clamped positive) verified by `tests/stylusbridge.rs` |
| 3 | 3.2 | Canvas OS-event filter (IPC-active) | `[x]` | OS pointer events in canvas rect filtered; panels/wheel preserved; unit tests |
| 3 | 3.3 | Eraser & tool bridging | `[x]` | ToolCommand + sample.tool mapping; mid-stroke swap; previous tool restored on lift |
| 3 | 3.4 | Disable self-updater and single-instance lock in companion mode | `[x]` | Main skips `Updates`, `single::is_first`, AppImage helpers in companion mode |
| 3 | 3.5 | Companion CLI/env hooks (initial file, dark mode, socket path) | `[x]` | `--stylusbridge <sock>`, positional `.excalidraw`, `STYLUSB_THEME`, `STYLUSB_COMPANION` |
| 4 | 4.1 | CMake `ExternalProject_Add` build of fork | `[x]` | `ENABLE_NATIVE_CANVAS` option builds/copies companion binary |
| 4 | 4.2 | CPack install, dependencies, MIT license notices | `[~]` | Install rules + MIT license/notices added; DEB/RPM clean-VM install pending |
| 4 | 4.3 | Docs (`README.md`, `docs/NATIVE_CANVAS.md`, safety updates) | `[x]` | Build, usage, protocol, troubleshooting, safety §11, baseline documented |
| 4 | 4.4 | CI: Rust core + desktop + fork parity + integration smoke | `[~]` | CI jobs added (fork tests + desktop `ENABLE_NATIVE_CANVAS=ON` + smoke); local equivalents green, clean-runner CI pending push |
| 5 | 5.1 | Hardware latency acceptance (pen-to-photon) | `[ ]` | Pending physical capture rig / display timestamp instrumentation |
| 5 | 5.2 | Full regression & interop matrix | `[~]` | Automated Rust/desktop/fork suites green; 4-transport × 2-mode hardware matrix pending |
| 5 | 5.3 | Go/no-go for Path 2 (unified Rust/egui) | `[x]` | Decision recorded in `docs/NATIVE_CANVAS.md`: not started, gated on WP5.1 |

---

## 3. Detailed work packages

## Phase 0 — Baseline, pin, and prove the upstream

### WP0.1 — Latency measurement harness
**Goal:** know the number to beat before writing integration code. `docs/PERFORMANCE_BASELINE.md:4,65-69` marks hardware baselines as pending.

- [ ] Choose measurement method on the target setup (Samsung SM-S928B + Fedora 44 KDE Plasma Wayland, per `docs/INCIDENTS.md:5`):
  - High-speed camera (≥240 fps) filming pen tip + display, counting frames from contact to first visible ink; **or**
  - Instrumented `InkPenSample.timestamp_ns` echoed back by the canvas with a `DISPLAY` timestamp and logged to a CSV.
- [ ] Record p50/p95/p99 pen-to-photon for:
  1. Current WebEngine + Excalidraw 0.18 prototype (if available),
  2. `excalidraw-rs` standalone driven by StylusBridge uinput (no IPC pressure),
  3. `excalidraw-rs` standalone driven by uinput + IPC pressure (after Phase 3).
- [ ] Capture `strace -c -f -e trace=write ./build/StylusBridge` during a 1000-packet stroke; confirm ~1 uinput write/frame.
- [ ] Commit raw CSVs + analysis to `docs/PERFORMANCE_BASELINE.md` or `docs/NATIVE_CANVAS_BASELINE.md`.
- **Exit gate:** reproducible baseline numbers on real hardware with transport (USB/Wi-Fi/BT) and display refresh noted.

### WP0.2 — Pin and fork `excalidraw-rs`
- [ ] Create fork of `Venom-a/excalidraw-rs` under the StylusBridge organization (or vendor as `stylusbridge-desktop/third_party/excalidraw-rs` submodule).
- [ ] Pin exact commit (candidate: `v1.8.0` tag `aebb5325` or latest inspected `e5238544`, 2026-12-29); record SHA in `README.md` and `docs/NATIVE_CANVAS.md`.
- [ ] Verify toolchain: edition 2024 requires Rust ≥1.85 (host has `rustc 1.101.0` per `docs/PERFORMANCE_BASELINE.md:7`).
- [ ] Run fork's test suite: `cargo test` — especially `tests/like_original.rs`, `tests/reference.rs`, `tests/render.rs`, `tests/ui.rs`.
- [ ] Disable upstream's built-in auto-updater (`src/update.rs`, `src/linux/appimage.rs`) in the fork so the companion binary is never replaced silently.
- **Exit gate:** fork builds offline from pinned source and `cargo test` passes.

### WP0.3 — Native standalone smoke test
- [ ] Build release binary: `cargo build --release` (~10 MB).
- [ ] Launch on the target KDE Plasma Wayland session; verify frameless window (`src/linux/window.rs`), canvas drawing, `.excalidraw` save/open round-trip, dark mode.
- [ ] Verify StylusBridge's uinput pen reaches the window (position, hover, tool); note whether pressure arrives (expected: `force = None` → simulated pressure, per §1.1).
- [ ] Note Wayland/X11 behavior of `src/linux/alt.rs` (uses `x11-dl`/`x11rb`) on the target session.
- **Exit gate:** usable native whiteboard driven by StylusBridge's existing uinput tablet mode.

---

## Phase 1 — Rust core sample sink

### WP1.1 — `InkPenSample` C ABI
**Files:** `stylusbridge-core/src/ffi.rs`, `stylusbridge-desktop/inkbridge.h`

- [ ] Add sample struct and callback typedef to `inkbridge.h` (keep C ABI, `extern "C"`):
  ```c
  typedef struct InkPenSample {
      int32_t x, y;            // mapped to target rect (device px)
      float pressure;          // after StylusBridge pressure curve, 0..1
      int32_t tilt_x, tilt_y;  // degrees
      uint8_t tool;            // 1 = pen, 2 = eraser
      uint8_t touching;        // 0 or 1
      uint8_t button_pressed;
      uint64_t timestamp_ns;
  } InkPenSample;

  typedef void (*InkPenSampleCb)(void *ctx, const InkPenSample *sample);
  void ink_stylus_set_canvas_sink(InkStylus *handle, InkPenSampleCb cb, void *ctx);
  ```
- [ ] Store `Option<(InkPenSampleCb, *mut c_void)>` in `InkStylus::Inner` (`ffi.rs:15-23`), guarded by the existing `Mutex<Inner>` — follows `docs/PRODUCTION_SAFETY.md` §1 (serialized handle access).
- [ ] `ink_stylus_set_canvas_sink` is idempotent and accepts null `cb` to unregister; null `handle` is a no-op.
- **Exit gate:** header and Rust signature match; C++ compilation clean with `-Wall -Wextra -Wpedantic`.

### WP1.2 — Non-blocking hook in `ink_stylus_feed`
**File:** `stylusbridge-core/src/ffi.rs:129-171`

- [ ] Inside `decoder.feed`, on `Decoded::Event(event)` after `engine.on_event(&event)` produces `Some(frame)`, extract mapped `x`, `y`, `pressure` directly from the produced `Frame` (`ET_ABSOLUTE` / `EC_ABSOLUTE_X|Y|PRESSURE`) — **or** add `StylusEngine::last_sample()` returning the same mapped values. Do not recompute geometry/pressure; guarantees zero golden-vector drift (§5 of `PRODUCTION_SAFETY.md`).
- [ ] Derive `tool` (1 pen / 2 eraser), `touching`, `button_pressed` from the same state used to build the frame (`stylus.rs:213-255`), and `timestamp_ns` from `monotonic_ns()`.
- [ ] Invoke the sink **only if registered**, via a direct function pointer call (no `Box<dyn Fn>`, no allocation, no `Mutex`, no syscalls inside the Rust core itself). The C++ callback does the nonblocking socket write.
- [ ] Uinput write remains identical; return bitmask semantics (`1 = frame`, `2 = tablet size changed`, `-1 = write error`) unchanged.
- **Exit gate:** `cargo run --release --example bench` shows no regression vs `docs/PERFORMANCE_BASELINE.md:28` (133.9 ns/event); no heap allocations in `ink_stylus_feed`.

### WP1.3 — Rust tests
- [ ] Unit test: callback receives exact mapped x/y/pressure for known packets + pressure curves; compare against uinput frame values.
- [ ] Unit test: null handle / null callback / unregister / repeated register are safe.
- [ ] Concurrency stress test: 4 threads calling `ink_stylus_feed`, `ink_stylus_watchdog_tick`, setters, and `ink_stylus_set_canvas_sink` concurrently (mirrors `ffi.rs::tests::concurrent_ffi_calls_are_serialized`).
- [ ] Re-run `cargo test` including golden-vector fixtures (`stylusbridge-core/tests/golden_vectors.rs`).
- **Exit gate:** all Rust tests green; TSan or stress loop clean.

---

## Phase 2 — Desktop IPC, launcher, and UI integration

### WP2.1 — Binary IPC protocol & `QLocalServer`
**New files:** `stylusbridge-desktop/canvasipc.h`, `canvasipc.cpp`

Socket path: `QStandardPaths::runtimeLocation() + "/stylusbridge-canvas-<pid>.sock"` (pass to companion via `--stylusbridge <path>`).

| Message | Wire format (little-endian) | Direction | Notes |
|---|---|---|---|
| `Hello` | magic `"SBCS"` + `uint16 version = 1` | Qt → child | optional handshake / ordering guard |
| `PenSample` | `uint8 type = 1` + 32-byte `InkPenSample` | Qt → child | fixed size, no framing ambiguity; coalesce/drop on backpressure |
| `ToolCommand` | `uint8 type = 2` + `uint8 tool` (0 restore, 1 pen, 2 eraser) | Qt → child | eraser barrel / pen-button mapping |
| `Status` | `uint8 type = 3` + `uint8 code` | child → Qt | ready / active / error |

- [ ] `QLocalServer` created with `listen(socketPath)`; remove stale socket file before/after.
- [ ] `QLocalSocket` configured with `QAbstractSocket::LowLatencyOption`; `setBufferedSize()` small (or direct `write()` without buffering per sample).
- [ ] C++ callback registered with `ink_stylus_set_canvas_sink` writes `PenSample` **only when a client is connected**; non-blocking; drop sample if `bytesToWrite()` exceeds a small high-water mark (e.g. 64 KB) — never block the 240 Hz producer.
- [ ] Verify exact byte counts / struct packing (`static_assert(sizeof(InkPenSample) == 32)` or explicit serialization; follow `PRODUCTION_SAFETY.md` §3).

### WP2.2 — `CanvasLauncher` (`QProcess` lifecycle)
**New files:** `stylusbridge-desktop/canvaslauncher.h`, `canvaslauncher.cpp`

- [ ] `Q_PROPERTY(bool running READ isRunning NOTIFY runningChanged)`.
- [ ] `start(const QString &socketPath, const QString &initialFile)`:
  - Launch pinned binary at `QCoreApplication::applicationDirPath() + "/../libexec/stylusbridge/excalidraw-rs"` (with install-prefix fallback lookup) and arguments `--stylusbridge <socketPath>`, optional `<file.excalidraw>`.
  - Set environment `QT_SCALE_FACTOR` / theme hints if needed; do **not** set `QTWEBENGINE_DISABLE_SANDBOX` (no WebEngine).
- [ ] `stop()`: unregister C ABI sink first → disconnect `QLocalSocket` → `QProcess::terminate()` with timeout → `kill()` fallback → `waitForFinished()` → close `QLocalServer`.
- [ ] Handle `QProcess::errorOccurred` / `finished` signals: emit `runningChanged(false)`, show actionable error in `backend.inputError` or a new `canvasError` property if binary missing/crashed.
- [ ] Optional: `setDarkMode(bool)` via CLI/env or IPC status message.
- **Exit gate:** no orphan child process on app exit; crash of child does not affect stylus input or Qt UI.

### WP2.3 — `Backend` and `Main.qml` integration
**Files:** `stylusbridge-desktop/backend.h`, `backend.cpp`, `Main.qml`

- [ ] `Backend` owns `CanvasLauncher` and `CanvasIpc`; add `Q_PROPERTY(bool canvasRunning ...)`, `Q_INVOKABLE void toggleCanvas()`, `Q_INVOKABLE void openCanvasFile(const QString &path)`.
- [ ] `syncRustSettings()` (`backend.cpp:226-246`): introduce `m_targetRectOverride` (empty by default). When Canvas mode is active, pass the canvas window's screen geometry (or full window rect) to `ink_stylus_set_target_screen`; on exit restore `m_screenRects[m_selectedScreen]`.
- [ ] `Main.qml`: sidebar button "Open Native Canvas" / "Close Native Canvas" next to the connection buttons; show `canvasError` if the companion binary is absent.
- [ ] Ensure `Backend::~Backend()` stops `CanvasLauncher` and unregisters the sink **before** `ink_stylus_free` (shutdown order in `PRODUCTION_SAFETY.md` §2).
- **Exit gate:** tablet maps 1:1 to canvas window; closing canvas restores tablet mode with zero input interruption; all existing settings still work.

### WP2.4 — Failure-mode & safety checks
- [ ] Canvas child not running → sink is `nullptr`, uinput path is byte-identical to before.
- [ ] Disconnect/reconnect Android transport while canvas is open → no stuck `BTN_TOUCH`, watchdog lift still fires (`docs/PRODUCTION_SAFETY.md` rules).
- [ ] Repeated toggle (open/close × 50) under ASan (`-DCMAKE_CXX_FLAGS="-fsanitize=address,undefined -g"`).
- **Exit gate:** ASan clean; no leaked sockets or processes.

---

## Phase 3 — Fork patches for native pen fidelity

All patches live in the pinned fork under `third_party/excalidraw-rs`; keep them minimal and upstream-friendly.

### WP3.1 — IPC listener and `egui::Event::Touch{force}` injection
**Files (fork):** `src/canvas.rs:1742-1790`, `src/app.rs` (`App::update`), new `src/stylusbridge.rs`

- [ ] Add `StylusBridgeLink` (Unix socket client, reconnecting, non-blocking read) started only when `--stylusbridge <sock>` is passed.
- [ ] On `PenSample`, push events into `egui::Context` via `ctx.input_mut(|i| i.events.push(...))` before `show_canvas`/`App::update` consumes `ctx.input(|i| i.events.clone())`:
  - `touching` transition 0→1: `Event::Touch { phase: Start, pos, force: Some(pressure), id, device_id }` + `Event::PointerMoved(pos)` + primary `Event::PointerButton { pressed: true }` (if required by `drag()`).
  - `touching` 1→1 while moving: `Event::Touch { phase: Move, pos, force: Some(pressure), .. }` + `Event::PointerMoved(pos)`.
  - `touching` 1→0: `Event::Touch { phase: End, pos, force: None, .. }` + primary `Event::PointerButton { pressed: false }`.
  - Note `canvas.rs:1788` `Event::PointerGone if !touch` — ensure `touch` flag and `canvas.force` are cleared on lift so strokes terminate cleanly.
- [ ] Map `pressure 0..1` to `f32`; guard against `0.0` (line `:1780` filters `*f > 0.0`, so a very light touch may need clamping to a small positive epsilon to preserve contact).
- **Exit gate:** real pressure variations produce variable-width strokes matching StylusBridge's configured pressure curve.

### WP3.2 — Canvas OS-event filter when IPC is active
- [ ] In `show_canvas`'s event loop (`src/canvas.rs:1773`), when `StylusBridgeLink::active()`, discard OS-origin `PointerMoved`, `PointerButton`, `Touch`, `PointerGone` events **for the canvas rect**; continue processing zoom/scroll and panel events.
- [ ] Keep `ui.interact(...)` hover state functioning with IPC-fed `PointerMoved`.
- **Exit gate:** pressing the pen produces exactly one stroke (no doubling/jitter); mouse/UI panels still respond to OS pointer.

### WP3.3 — Eraser and tool bridging
- [ ] On `ToolCommand`, set `app.tool = Tool::Eraser` and remember the previous tool; on tool release (`BTN_TOOL_PEN` or button up) restore it (mirrors Excalidraw web's `POINTER_BUTTON.ERASER = 5` behavior in `packages/excalidraw/components/App.tsx:7955`).
- [ ] Alternatively, if `canvas.rs` handles `PointerButton::Secondary` as erase, synthesize that via IPC.
- [ ] Wire `InkPenSample.tool == 2` (eraser tool type from Android) to the same handler so barrel button and eraser nib both work.
- **Exit gate:** mid-stroke pen↔eraser swap and barrel-button erasing work without leaving a stuck tool.

### WP3.4 — Companion-mode hardening
- [ ] `--stylusbridge <sock>` bypasses `single::is_first` (`src/main.rs:13-18`) and `update::Updates::new()` (`src/main.rs:38`) so StylusBridge fully owns the process lifecycle.
- [ ] Suppress AppImage-specific `appimage::begin()` / `fill_in_libraries()` (`src/main.rs:9,33`) when launched from StylusBridge; ensure bundled libraries/fonts resolve from installed paths.
- **Exit gate:** companion binary never self-updates, never steals single-instance lock, works when installed without FUSE.

### WP3.5 — Companion CLI/env hooks
- [ ] Accept optional `.excalidraw` file path as positional arg (already supported by `src/main.rs:21-22`).
- [ ] Accept dark-mode/theme override via env or IPC `Status`.
- [ ] Run fork's full test suite (`cargo test`, incl. `tests/like_original.rs`) after every patch set; record intentional behavioral deltas in `ON_PURPOSE` style (mirroring `tests/like_original.rs:10`).
- **Exit gate:** fork tests green; companion integration tests added for IPC event mapping.

---

## Phase 4 — Build, packaging, documentation, CI

### WP4.1 — CMake integration
**File:** `stylusbridge-desktop/CMakeLists.txt`

- [ ] Add `option(ENABLE_NATIVE_CANVAS "Build and install the native excalidraw-rs companion canvas" OFF)`.
- [ ] When ON: `find_program(CARGO_EXECUTABLE cargo REQUIRED)`; `ExternalProject_Add(excalidraw_rs_companion SOURCE_DIR ${CMAKE_CURRENT_SOURCE_DIR}/third_party/excalidraw-rs BUILD_COMMAND cargo build --release ... INSTALL_COMMAND cmake -E copy <binary> ${CMAKE_CURRENT_BINARY_DIR}/excalidraw-rs)`; `add_dependencies(StylusBridge excalidraw_rs_companion)`; `target_compile_definitions(StylusBridge PRIVATE ENABLE_NATIVE_CANVAS)`; add `canvaslauncher.cpp`, `canvasipc.cpp`.
- [ ] Keep default OFF until Phase 5 acceptance so existing builds/CPack are unaffected.
- **Exit gate:** fresh `cmake -B build -DENABLE_NATIVE_CANVAS=ON -DBUILD_TESTING=ON && cmake --build build && ctest --test-dir build` green.

### WP4.2 — Packaging
- [ ] `install(PROGRAMS ${CMAKE_CURRENT_BINARY_DIR}/excalidraw-rs DESTINATION libexec/stylusbridge)` when enabled.
- [ ] Append `libexec/stylusbridge/excalidraw-rs` to CPack file list; add MIT license + `licenses/` from fork to package docs.
- [ ] No new system runtime dependency beyond existing OpenGL/EGL (glow) and the Rust static binary; remove any FUSE/AppImage assumption for packaged installs.
- [ ] Verify `cpack -G DEB` and `cpack -G RPM` produce installable packages; test on a clean VM.
- **Exit gate:** packaged StylusBridge launches companion canvas without root/FUSE/network.

### WP4.3 — Documentation
- [ ] `README.md`: new "Native Canvas" section — build flag, features, pen/eraser support, MIT attribution for `excalidraw-rs` and ported algorithms.
- [ ] `docs/NATIVE_CANVAS.md`: architecture, IPC protocol, fork patch inventory, upstream pin SHA + update procedure, troubleshooting (missing binary, no pressure, duplicate strokes).
- [ ] Update `docs/PRODUCTION_SAFETY.md` §1/§2/§5/§7 with the new C ABI callback + QProcess lifecycle invariants.
- [ ] Update `docs/RUST_REWRITE_PLAN.md` status table if WP5 cleanup interacts with these files.

### WP4.4 — CI
- [ ] Add job: fork `cargo test` (including `tests/like_original.rs`).
- [ ] Add job: desktop CMake build with `-DENABLE_NATIVE_CANVAS=ON` + `ctest`.
- [ ] Add smoke test: launch `StylusBridge` + companion with a synthetic `InkPenSample` stream over the Unix socket; assert `.excalidraw` output is created and contains a freedraw element with `pressures` matching input.
- **Exit gate:** CI green on clean runner; upstream SHA bump PR shows parity diffs.

---

## Phase 5 — Hardware acceptance and decision gate

### WP5.1 — Latency acceptance
- [ ] Repeat WP0.1 measurement with the full Phase 1–3 stack on SM-S928B + Fedora 44 KDE Plasma Wayland.
- [ ] Acceptance targets (to be confirmed against WP0.1 baseline):
  - p50 pen-to-photon ≤ 20 ms at 60 Hz display (or within ~2 display frames of the measured physical floor),
  - no visible difference between USB AOA and Wi-Fi on a local network beyond transport jitter,
  - `strace -c -f -e write` ≈ 1 uinput write/frame in tablet mode,
  - zero heap allocations in `ink_stylus_feed` with sink registered.
- [ ] Commit results to `docs/NATIVE_CANVAS_BASELINE.md`.

### WP5.2 — Regression & interop matrix
| Axis | Cases |
|---|---|
| Transports | USB AOA, Home Wi-Fi, Wi-Fi Direct, Bluetooth |
| Modes | Tablet mode (canvas closed), Canvas mode (canvas open), toggle mid-stroke |
| Input | pressure curve soft/linear/firm/custom, hover→touch→hover, tilt, pen button (eraser/right/middle/nothing), mid-stroke pen/eraser swap, palm rejection (`stylusOnly`) |
| Settings | keep-proportions on/off, swap-axis on/off, dark mode, multi-monitor selection |
| Lifecycle | cable pull / Wi-Fi drop watchdog lift, app restart without reinstall, child crash, 50× open/close under ASan |
| Files | `.excalidraw` open/save/autosave, PNG/SVG export, copy/paste with Excalidraw web |
| Parity | All existing desktop `ctest`, Rust `cargo test`, Android `./gradlew test` suites unchanged and green |

### WP5.3 — Go/no-go for Path 2 (optional future)
- [ ] If WP5.1 shows the remaining `uinput → compositor → winit` hop is still above target, evaluate **Path 2**: unified Rust/egui desktop host feeding `PenEvent` directly into `egui::Context`, eliminating uinput and IPC for the canvas.
- [ ] Record decision and rationale in `docs/NATIVE_CANVAS.md`; do not start Path 2 without explicit sign-off (it entails porting the Qt/QML settings UI).

---

## 4. Technical specifications

### 4.1 `InkPenSample` field derivation

| Field | Source (no recomputation) |
|---|---|
| `x, y` | `EC_ABSOLUTE_X`, `EC_ABSOLUTE_Y` in `Frame` produced by `StylusEngine::on_event` (`stylus.rs:244-246` → `geometry.map`) |
| `pressure` | `EC_ABSOLUTE_PRESSURE` in `Frame` (`stylus.rs:249-251` → `PressureLut::evaluate_float`), 0..65535 → 0..1 |
| `tilt_x, tilt_y` | `EC_ABSOLUTE_TILT_X`, `EC_ABSOLUTE_TILT_Y` in `Frame` (degrees, res 57) |
| `tool` | `target_tool` from `stylus.rs:216-220` (1 pen, 2 eraser) |
| `touching` | `is_touching` from `stylus.rs:223` |
| `button_pressed` | `is_button_pressed` from `stylus.rs:213` |
| `timestamp_ns` | `monotonic_ns()` at feed time |

### 4.2 Thread and lifetime ownership

| Object | Thread(s) | Rule |
|---|---|---|
| `InkStylus` (`Mutex<Inner>`) | transport thread(s), watchdog, Qt UI | All C ABI calls serialize through `with_inner`; sink callback invoked while lock held, so it must be nonblocking (§1 of `PRODUCTION_SAFETY.md`) |
| `CanvasIpc` | callback thread + Qt GUI thread | `QLocalSocket` created/owned on Qt thread; callback writes via queued invocation or a lock-free bounded byte ring drained on Qt thread — **no blocking wait in callback** |
| `CanvasLauncher` / `QProcess` | Qt GUI thread | Owns child lifetime; unregister sink before stop; stop before `ink_stylus_free` |
| `StylusBridgeLink` (fork) | child main thread | Reads socket nonblocking once per egui frame; pushes events into `egui::Context`; reconnect with backoff if parent restarts |

### 4.3 Shutdown sequence (mandatory)

1. `ink_stylus_set_canvas_sink(m_rustStylus, nullptr, nullptr)`
2. Stop producers (USB capture, Wi-Fi QThread, Bluetooth server) — existing `Backend::~Backend()` order
3. Stop watchdog; `CanvasLauncher::stop()` (disconnect socket → terminate child → close `QLocalServer`)
4. `ink_stylus_free(m_rustStylus)`
5. Destroy UI mirrors

### 4.4 Backpressure policy

If `QLocalSocket::bytesToWrite() > 65536`: drop incoming `PenSample` (count drops in a diagnostic counter exposed to QML/console). **Never** block the transport thread; a stalled companion must not stall the stylus hot path or the uinput device.

---

## 5. Risk register

| Risk | Impact | Mitigation |
|---|---|---|
| Upstream `excalidraw-rs` is 4 days old, single maintainer, rapid releases | High | Pin exact commit; fork; run `tests/like_original.rs` on every upstream bump; keep patches small and upstreamable |
| `egui::Event::Touch` injection doesn't drive `canvas.rs` pressure path as expected | High | Prototype in WP3.1 before full IPC; add a clean fork API `push_stylus_force()` if synthetic touch events prove brittle |
| Duplicate input from uinput + IPC | High | Canvas OS-event filter (WP3.2), verified by single-stroke test |
| Wayland/XWayland tablet delivery differences | Medium | WP0.3 smoke test on KDE Plasma Wayland; `src/linux/alt.rs` X11 helpers may degrade on Wayland |
| Callback blocks 240 Hz hot path | High | Nonblocking ring/socket write + drop-on-backpressure (§4.4); benchmark gate in WP1.2 |
| UAF / use-after-free during teardown | High | Mandatory shutdown sequence (§4.3) + ASan stress in WP2.4 |
| License compliance (MIT + AGPL-3.0-or-later) | Medium | Include `excalidraw-rs` MIT `LICENSE`, `licenses/` notices, and perfect-freehand/rough attributions in CPack |
| Companion binary missing on user machine | Low | CMake/CPack always installs it when `ENABLE_NATIVE_CANVAS=ON`; `canvasError` shown otherwise; tablet mode unaffected |
| No live collaboration / share links | Low | Documented non-goal; `.excalidraw` file and clipboard interop with Excalidraw web preserved |

---

## 6. Milestone summary (check-off view)

- [~] **M0 — Proven baseline:** WP0.1, WP0.2, WP0.3 (hardware capture pending)
- [x] **M1 — Samples available in C++:** WP1.1, WP1.2, WP1.3
- [x] **M2 — Companion launches and receives samples:** WP2.1, WP2.2, WP2.3, WP2.4 (ASan stress pending)
- [x] **M3 — Real pen latency & pressure in native canvas:** WP3.1, WP3.2, WP3.3, WP3.4, WP3.5
- [~] **M4 — Shippable build:** WP4.1, WP4.2, WP4.3, WP4.4 (clean-VM package install pending)
- [ ] **M5 — Accepted on hardware:** WP5.1, WP5.2, WP5.3 (Path 2 no-go recorded; hardware acceptance pending)

---

## 7. Contingency: embedded WebEngine Excalidraw 0.18

Only pursue if the native `excalidraw-rs` fork proves unmaintainable or fails feature requirements. Earlier research established:
- Qt 5.15 WebEngine = Chromium 87; `Object.hasOwn` polyfill needed (`packages/excalidraw/fonts/Fonts.ts:428`), CSS `:has()` degrades; Excalidraw's own `polyfill.ts` covers `.at`/`findLast`/`toSorted`.
- Requires local `QTcpServer` serving offline `canvas/dist/` (fonts from `dist/prod/fonts`, `window.EXCALIDRAW_ASSET_PATH = "/"`), `WebEngineView { webChannel: WebChannel { ... } }` over Chromium IPC, and ~150 MB of QtWebEngine runtime deps.
- Pen arrives via uinput → compositor → Chromium `PointerEvent` (pressure likely works, eraser button 5 needs verification), costing ~10–30 ms more than the native path.

This roadmap does **not** implement the contingency unless M3/M5 rejects the native path.
