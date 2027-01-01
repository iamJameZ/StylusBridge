# InkBridge Rust Core — Detailed Plan & Roadmap

**Status:** Implementation in progress — initial source commit delivered (see below)
**Scope:** Performance-oriented rewrite of the Android and Linux desktop *input hot paths* into a shared Rust core
**License:** AGPL-3.0-or-later (all new Rust code and bindings must carry the same license)

### Implementation status (initial source commit)

| Work package | State | Delivered |
|---|---|---|
| WP0 — Baseline & golden vectors | Partial | Shared fixtures in `stylusbridge-core/tests/fixtures/` loaded by Rust/C++/Kotlin golden tests; Rust bench harness + `docs/PERFORMANCE_BASELINE.md`; device strace/Perfetto capture pending |
| WP1 — `wire` + `crypto` | **Done** | `stylusbridge-core/src/{wire,crypto}.rs`, pure-Rust SHA-256/HMAC-SHA256, unit tests |
| WP2 — desktop hot path + C ABI | **Done** | `pressure`, `geometry`, `stylus`, `uinput`, `ffi`, `inkbridge.h`; CMake `USE_RUST_CORE` option; all 3 transports feed `ink_stylus_feed`; legacy C++ path kept behind `USE_RUST_CORE=OFF` |
| WP3 — Android native ring + JNI | **Done** | `android.rs` JNI, `NativeCore.kt`, `NativeQueue.kt`, `PacketSink.kt`; `TouchListener` batches historical samples in one native call; JVM fallback keeps unit tests runnable |
| WP4 — Rust-owned transport I/O | Implemented (hardware matrix pending) | Desktop Bluetooth direct callback; Rust Wi-Fi transport behind `USE_RUST_WIFI` (Qt fallback tested); Android native fd transports for USB/TCP and JNI stream sink for RFCOMM with shared 100 ms heartbeat; Kotlin fallback when native `.so` absent |
| WP5 — Legacy cleanup & release | Not started | Dead C++ files (`hid.cpp`, `log.c`, `error.c`, etc.) retained for `test_virtualstylus` until tests are ported |
| Native Canvas companion | Implemented (hardware acceptance pending) | Pinned `excalidraw-rs` fork in `stylusbridge-desktop/third_party/excalidraw-rs`; `InkPenSample` sink in `ffi.rs`/`inkbridge.h`; `canvasipc`/`canvaslauncher`; `ENABLE_NATIVE_CANVAS`; docs in `docs/NATIVE_CANVAS.md`, roadmap in `docs/NATIVE_CANVAS_ROADMAP.md` |

---

## 1. Objective and constraints

### 1.1 Objective

Reduce end-to-end stylus latency and jitter by moving the per-sample work on both sides of the wire into a shared, zero-allocation Rust core, without changing the user-visible behavior, UI frameworks, or wire protocol.

"Performance" here means three measurable things, in priority order:

1. **Tail latency / jitter** on the UI thread (Android) and in the input thread (desktop) — no GC pauses, no allocator calls, no lock convoys on the 240 Hz+ sample path.
2. **Syscalls per pen sample** on desktop (`/dev/uinput`) and per-batch on Android (AOA fd / TCP / RFCOMM).
3. **CPU time per packet**, especially floating-point math (tilt trig, pressure curve, coordinate mapping).

### 1.2 Hard constraints

| Constraint | Source | Implication |
|---|---|---|
| Wire format frozen: 22-byte little-endian `PenPacket`, heartbeat `0x7F` × 22, tablet-size `toolType=100`/`action=64` | `inkbridge-desktop/protocol.h`, `TouchListener.kt:207-225`, `tests/test_packetdecoder.cpp` | Rust must emit/parse byte-identical packets; version interop is promised in `RELEASE_NOTES.md` and `README.md` |
| Wi-Fi handshake v2 (`INKB`, 16-byte nonces, HMAC-SHA256 over role + nonces) and 14-byte discovery probe | `WifiHandshake.kt:17-59`, `wificlient.cpp:6-30` | Shared implementation must be golden-vector tested against both current implementations |
| Desktop: Qt 5.15 (Quick/Qml/Core/Gui/Svg/Widgets/Network/Bluetooth), C++20, CMake 3.16+, GCC 11, libusb-1.0, `/dev/uinput` | `inkbridge-desktop/CMakeLists.txt:1-60`, `README.md:74-81` | Rust is linked as a `staticlib` with C ABI; no Qt 6 migration in this project |
| Android: `minSdk = 24`, `compileSdk = 34`, JVM target 11, AGP + Kotlin/Compose | `inkbridge-android/app/build.gradle.kts:15-63` | NDK build for `arm64-v8a`, `armeabi-v7a`, `x86_64`; JNI on API 24+ |
| Kernel proximity protocol: tool changes must be isolated in their own `EV_SYN` reports to avoid `SYN_DROPPED` | `virtualstylus.cpp:180-239`, `:299-364` | Rust `StylusEngine` must reproduce the exact 3-phase report sequence and all error-recovery paths |
| Zero bloat / simple build | `README.md` key features & installation | Rust must be optional-to-build at first; no mandatory toolchain for users building from source until Phase 5 |

### 1.3 Non-goals

- Rewriting Qt/QML desktop UI (`Main.qml`, `backend.cpp` properties, `Backend` settings/screen enumeration, Wi-Fi fix helper).
- Rewriting Android Compose UI / Activity / ViewModel / Android framework services (`WifiDirectService`, `HomeWifiService`, Bluetooth discovery).
- Replacing `libusb`, BlueZ, NetworkManager, or Android `UsbManager` — OS APIs stay where they are.
- Increasing coordinate/precision resolution in the wire protocol (Android already quantizes x/y to 32767 in `TouchListener.kt:196-197`; desktop scales to `ABS_MAX_VAL = 65535` in `constants.h:2`). That is a separate protocol-version decision.
- Speeding up the network/USB physical link — Rust cannot improve propagation delay.

---

## 2. Evidence: current hot path and bottlenecks

Pipeline (all three transports converge on the same sink):

```
Android UI thread                          transport                        desktop input thread
MotionEvent ─► TouchListener.sendSample ─► PacketRingBuffer ─► [AOA fd | TCP | RFCOMM]
   (tilt trig, quantization)                    │                              │
                                       writer thread (100ms HB)       PacketDecoder::feed
                                                                               │
                                                                    VirtualStylus::handleAccessoryEventData
                                                                               │
                                                                    uinput.c::send_uinput_event (N writes)
                                                                               │
                                                                     /dev/uinput ─► kernel/libinput
```

### 2.1 Desktop findings (source 54)

| # | Location | Finding | Cost class |
|---|---|---|---|
| D1 | `virtualstylus.cpp:174`, `:364` | `Error * err = new Error();` then `delete err;` per event; `struct Error` is 1032 bytes (`error.h:4-9`) and `err->code` is never checked | ~250 KB/s heap churn at 240 Hz + allocator lock |
| D2 | `virtualstylus.cpp:78-111, 233-235, 301-332, 360-361`; `uinput.c:127-136` | Each `input_event` (24 bytes) is a separate `write()` syscall: **8–10 syscalls per ordinary frame**, up to ~18 during a tool swap or pen lift | Dominant per-sample kernel overhead |
| D3 | `virtualstylus.cpp:175`, `:28-29`, `:120-134` | `system_clock::now()` per event + `steady_clock::now()`; watchdog thread wakes every 50 ms and takes `m_mutex` | Clock reads + lock contention |
| D4 | `virtualstylus.cpp:155` → `pressuretranslator.cpp:114-122` | Nested mutexes (`m_mutex` → `PressureTranslator::m_mutex`) and Fritsch–Carlson cubic Hermite evaluation with `double` math per event | Lock + CPU per sample |
| D5 | `virtualstylus.cpp:271`, `:428-438`; `displayscreentranslator.cpp:44-48` | `QSizeF::scaled()` keep-proportions math (and, on the legacy path, `QScreen::geometry()`) recomputed per event | Qt calls + CPU per sample |
| D6 | `virtualstylus.cpp:258-296` | ~10 `double` divisions/multiplications for coordinate mapping per sample | CPU per sample |
| D7 | `packetdecoder.cpp:10-64` | `std::function` indirect calls per packet, `std::all_of` heartbeat scan, `memcpy` into `PenPacket` | Small but on every packet |
| D8 | `wificlient.cpp:240-256` | `QTcpSocket::readAll()` allocates a `QByteArray` per `readyRead`; `MAGIC + VERSION + ...` allocations in probe/handshake (`:180`, `:259-310`) | Allocation per read on Wi-Fi path |
| D9 | `bluetoothserver.cpp:161-174` → `backend.cpp:94` | `readyRead` re-emits `QByteArray` via queued Qt signal per chunk | Extra event-loop hop per chunk |
| D10 | `accessory.cpp:29-79` | `libusb_bulk_transfer` with 512-byte stack buffer, 200 ms timeout; decode → stylus callback chain in C++ | Fine I/O, but C++ decode/stylus cost |
| D11 | `backend.cpp:595-660` | USB auto-connect polls the bus every 1 s; `qDebug()` in various paths | Setup only — not hot path |
| D12 | `hid.cpp` (332 lines), `log.c` (48 lines), `filepermissionvalidator.cpp`, `parseAccessoryEventDataLine` (`accessory.cpp:83`) | Dead/legacy code: not in `CMakeLists.txt`, `log.c` declares `log_*_rust` functions from a nonexistent `log.rs` | Delete, do not port |

### 2.2 Android findings (source 55)

| # | Location | Finding | Cost class |
|---|---|---|---|
| A1 | `TouchListener.kt:201-202`, `StylusTilt.kt:20-24` | Per sample: 2 × `atan2` + `sin` + `cos` (4 transcendentals), repeated for every historical sample (`TouchListener.kt:159-179`) | CPU on UI thread |
| A2 | `TouchListener.kt:207-225` | `synchronized(buffer)` + 7 `ByteBuffer` writes + `outputStream.write(...)` inside the lock, on the UI thread, once per 22-byte packet | Monitor + JNI/copy per packet |
| A3 | `PacketRingBuffer.kt:26-35`, `:37-54` | `synchronized(lock)` + `lock.notify()` per 22-byte packet; drain takes lock and copies entire batch into a second `drainBuffer` | Two locks + two copies per batch |
| A4 | `PacketRingBuffer.kt:65-76` | On overflow, `evictOne()` scans up to 256 entries and shifts them with repeated `System.arraycopy` **while holding the lock on the UI thread** | O(n) worst case on UI thread |
| A5 | `UsbStreamService.kt:90-109`, `BluetoothStreamService.kt:136-161`, `WifiPenServer.kt:93-106` | Three duplicated writer loops with 100 ms heartbeats over `OutputStream` wrappers | Duplicated logic + one extra copy |
| A6 | `WifiHandshake.kt`, `WifiDiscoveryResponder.kt` | Correct but duplicated protocol logic with desktop `wificlient.cpp` | Maintenance/parity risk, not latency |

### 2.3 What Rust can and cannot improve

- **Can:** eliminate D1–D7, A1–A4 (heap allocation per sample, per-field syscalls, nested locks, trig/geometry math, JVM monitors/GC pressure), and unify protocol implementations (D7/A6).
- **Modestly:** D8/D9/A5 (fewer intermediate copies and event-loop hops when the transport is owned by Rust).
- **Cannot:** USB/TCP/RFCOMM link latency, Android `MotionEvent` delivery cadence, Qt/QML rendering, protocol quantization.

---

## 3. Target architecture

### 3.1 Single shared crate

```
inkbridge-rust/                      # new top-level workspace
├── Cargo.toml                       # workspace: members = ["core", "desktop-ffi", "android"]
├── core/                            # no UI, no Qt, no Android deps
│   ├── Cargo.toml                   # std (Linux); Android uses std too (NDK supports it)
│   └── src/
│       ├── lib.rs
│       ├── wire.rs                  # PenPacket(22B), PacketDecoder, heartbeat, tablet-size
│       ├── crypto.rs                # HMAC-SHA256 handshake v2, discovery probe
│       ├── pressure.rs              # PressureCurve (Fritsch–Carlson) + 4097-entry LUT
│       ├── geometry.rs              # cached screen/tablet/keep-proportions/swap-axis math
│       ├── stylus.rs                # StylusEngine state machine + uinput frame builder
│       ├── ring.rs                  # fixed-capacity packet ring + drop-oldest-move policy
│       └── uinput.rs                # Linux ioctl setup + batched /dev/uinput write
├── desktop-ffi/                     # cbindgen C ABI for C++20/CMake
│   ├── Cargo.toml                   # crate-type = ["staticlib"]
│   ├── cbindgen.toml
│   └── src/lib.rs
└── android/                         # cargo-ndk + jni crate
    ├── Cargo.toml                   # crate-type = ["cdylib"]
    └── src/lib.rs
```

### 3.2 Module contracts

**`wire.rs`** — `const PACKET_SIZE: usize = 22;`, `struct PenPacket { tool_type: u8, action: u8, x: i32, y: i32, pressure: i32, tilt_x: i32, tilt_y: i32 }` with `from_le_bytes`/`to_le_bytes`, `enum Decoded { Event(PenEvent), Heartbeat, TabletSize { w: i32, h: i32 } }`, and `struct PacketDecoder { pending: [u8; 22], pending_len: usize, event_count: u32 }` with `fn feed(&mut self, &[u8], &mut impl FnMut(Decoded))`. Zero heap allocation, `#[derive(Debug, Clone, Copy, PartialEq)]` for golden tests.

**`crypto.rs`** — `hmac_sha256(key, data) -> [u8; 32]` using `hmac` + `sha2` (pure Rust, no OpenSSL), `handshake_tablet_step` and `handshake_pc_step` implementing v2 exactly as `WifiHandshake.kt:30-58` and `wificlient.cpp:259-310`, plus `is_discovery_question(&[u8; 14])` / `make_discovery_answer`.

**`pressure.rs`** — `PressureCurve` with 4 control points (matching `pressuretranslator.cpp:11-90`), serialized format `"x y; x y; x y; x y"` (`pressuretranslator.cpp:92-112`), plus `PressureLut([u16; 4097])` built once on `set_curve`. Per-event pressure lookup becomes `lut[(pressure * 4096.0) as usize]`, giving the same 0..65535 output as `getResultingPressure` with no lock and no `double` Hermite evaluation. Verify max deviation vs C++ ≤ 1 LSB over all 4097 inputs; store the exact Fritsch–Carlson formula in Rust to match bit-for-bit where feasible.

**`geometry.rs`** — `struct Geometry { target_rect, total_rect, input_w, input_h, tablet_size, swap_axis, keep_proportions, active_area }` with `fn recompute()` called only by setters. `fn map(&self, x: i32, y: i32) -> (i32, i32)` uses `f32`/integer arithmetic to reproduce `virtualstylus.cpp:258-296` and `activeAreaLocked()` (`:428-438`). Note the desktop legacy fallback (`DisplayScreenTranslator`) can be modeled as a `GeometryMode::Stretched | Fixed | TargetScreen` enum.

**`stylus.rs`** — `struct StylusEngine` owning all state currently in `VirtualStylus` (`virtualstylus.h:55-95`): `fd: Option<RawFd>`, `active_tool`, `is_touching`, `button_pressed`, `click_key`, `pen_button`, `last_event_ns: AtomicU64`, `last_alive_ns: AtomicU64`, `watchdog_running: AtomicBool`, plus `Geometry` and `PressureLut`. Public entrypoints:
- `fn on_event(&mut self, event: &PenEvent, writer: &mut impl UinputSink)`
- `fn note_stream_alive(&self)`, `fn release_pen(&mut self, writer: &mut impl UinputSink)`
- `fn watchdog_tick(&mut self, writer: &mut impl UinputSink)` — called from a Rust watchdog thread or a C++ thread; timeouts: 150 ms hover, 1500 ms stream (`virtualstylus.cpp:20-27`).
- `fn frame(&mut self, event: &PenEvent, out: &mut [input_event; MAX_FRAME_EVENTS]) -> usize` — pure, testable frame construction; then a single `write_all` of `&out[..n]`.

`MAX_FRAME_EVENTS ≈ 24` covers the worst case (proximity-out + proximity-in + touch-down + axes + click + timestamp + sync). `UinputSink` is a trait so tests can record frames without `/dev/uinput` (mirroring `tests/test_virtualstylus.cpp`'s fake uinput map).

**`ring.rs`** — `struct PacketRing<const N: usize>` backed by `Box<[PenPacket; N]>` (default `N = 256`, ~5.6 KB, matching `PacketRingBuffer.DEFAULT_CAPACITY`). Single-producer/single-consumer lock-free via `AtomicU32` head/tail (cache-line padded) with:
- `try_push(&self, packet: PenPacket) -> Result<(), Full>` → on full, invoke `evict_one` (find first move, skip it in O(1) by advancing head or marking tombstone; if all are transitions, advance head by 1) — preserving `PacketRingBufferTest.kt` semantics: down/up/latest always survive, oldest *move* is dropped.
- `drain_into(&self, out: &mut [u8]) -> usize` → copy contiguous run(s) directly into caller's write buffer; notify consumer via `Condvar`/futex only when transitioning from empty.
- `clear()` on connect/disconnect.

**`uinput.rs`** — port `setup_abs`, `setup`, `init_stylus`, `init_uinput_stylus`, `destroy_uinput_device`, `send_uinput_event` (`uinput.c:18-136`) using `libc` ioctls. `setup_abs` parameters must stay exact: `ABS_X/Y` 0..65535 res 1, `ABS_PRESSURE` 0..65535 res 12, `ABS_TILT_X/Y` -90..90 res 57 (`:74-84`). Key difference: `write_all` once per composed frame instead of per-event.

### 3.3 FFI boundaries

**Desktop C ABI (`desktop-ffi`, header generated by `cbindgen`):**

```c
typedef struct InkStylus InkStylus;          // opaque
typedef struct InkDecoder InkDecoder;
typedef struct InkRing InkRing;
typedef struct InkPressureCurve InkPressureCurve;

/* Opaque handle lifecycle (all returns 0 = ok, negative = errno-like) */
InkStylus*   ink_stylus_new(void);
void         ink_stylus_free(InkStylus*);
int          ink_stylus_init_uinput(InkStylus*, const char* name, char* err_buf, size_t err_len);
void         ink_stylus_destroy_uinput(InkStylus*);

/* Hot path: feed raw bytes from USB/TCP/BT; Rust decodes, maps, builds one frame, writes once */
int          ink_stylus_feed(InkStylus*, const uint8_t* data, size_t len);
void         ink_stylus_note_stream_alive(InkStylus*);
void         ink_stylus_release_pen(InkStylus*);
void         ink_stylus_watchdog_tick(InkStylus*);

/* Settings (called on change only, never per event) */
void         ink_stylus_set_target_screen(InkStylus*, int x, int y, int w, int h);
void         ink_stylus_set_total_geometry(InkStylus*, int x, int y, int w, int h);
void         ink_stylus_set_input_resolution(InkStylus*, int w, int h);
void         ink_stylus_set_tablet_size(InkStylus*, int w, int h); /* returns bool changed via out param if needed */
void         ink_stylus_set_swap_axis(InkStylus*, bool);
void         ink_stylus_set_keep_proportions(InkStylus*, bool);
void         ink_stylus_set_pen_button(InkStylus*, int32_t);
void         ink_stylus_set_pressure_curve(InkStylus*, const double* xy_points, size_t count);

/* Wire/crypto helpers (for Qt transports / tests) */
InkDecoder*  ink_decoder_new(void);
void         ink_decoder_free(InkDecoder*);
/* Callbacks: on_event(tool,action,x,y,pressure,tiltX,tiltY), on_heartbeat, on_tablet_size */
int          ink_decoder_feed(InkDecoder*, const uint8_t*, size_t, ...);
int          ink_verify_pc_proof(const char* password, const uint8_t* tablet_nonce,
                                 const uint8_t* pc_nonce, const uint8_t* mac);
int          ink_make_tablet_proof(const char* password, const uint8_t* tablet_nonce,
                                   const uint8_t* pc_nonce, uint8_t* out_mac);
```

C++ ownership rule: C++ never frees a Rust-allocated pointer except through the matching `ink_*_free`; Rust never stores a C++ `QObject*` beyond a callback pointer registered with explicit lifetime tied to the owning `Backend`.

**Android JNI (`android`, `jni` crate):**

```kotlin
// Kotlin side (new JNI facade, e.g. NativeCore.kt)
object NativeCore {
    init { System.loadLibrary("inkbridge_core") }
    external fun create(capacityPackets: Int): Long
    external fun destroy(handle: Long)
    external fun setStylusOnly(handle: Long, stylusOnly: Boolean)
    /** Called ONCE per MotionEvent with all historical samples packed into [samples]:
     *  layout per sample: toolType, action, x, y, pressure, tiltRad, orientationRad (7 floats/ints) */
    external fun onMotionEvent(handle: Long, viewW: Float, viewH: Float, samples: FloatArray, count: Int)
    external fun connectUsb(handle: Long, fd: Int): Boolean    // ParcelFileDescriptor.detachFd()
    external fun connectTcp(handle: Long, host: String, port: Int, password: String): Boolean
    external fun connectRfcomm(handle: Long, fd: Int): Boolean
    external fun close(handle: Long)
}
```

Rust owns the native ring and the writer thread(s). The JNI call from `onTouch`/`onGenericMotion` does: read `MotionEvent` fields into a reusable `FloatArray` (either passed from Kotlin or filled in Rust via JNI `GetFloatArrayRegion`) → compute tilt → pack 22-byte packets → `ring.try_push` → return. **One JNI transition per `MotionEvent`, not per sample.**

### 3.4 Threading model

| Side | Threads | Synchronization |
|---|---|---|
| Android | UI thread (producer) → Rust writer thread (consumer) | Lock-free SPSC atomics + `Condvar` when idle |
| Desktop USB | `Backend::autoConnectLoop` (libusb scan/reconnect) → Rust `ink_stylus_feed` on same thread | No cross-thread sharing of `StylusEngine` |
| Desktop Wi-Fi | `inkbridge-wifi` QThread (`QThread::TimeCriticalPriority`, `backend.cpp:73`) → Rust `ink_stylus_feed` | Same thread as socket reads |
| Desktop Bluetooth | Qt main thread (`readyRead`) → Rust `ink_stylus_feed` | `StylusEngine` called from only one transport at a time; watchdog holds short mutex/atomic snapshot |
| Desktop watchdog | Rust background thread (50 ms tick) | `AtomicU64` last-event/last-alive + short `Mutex` for `uinput` fd write |

Rule: `StylusEngine::on_event` and `watchdog_tick` must never race on the `uinput` fd. Use a single `Mutex<RawFd>` held only around the final `write_all` (one syscall), with state guarded by `Mutex<StylusState>` acquired by both. This matches the existing guarantee in `backend.cpp:35` ("VirtualStylus locks internally, so each transport can call it directly from its own thread").

---

## 4. Work packages

### WP0 — Baseline, tooling, and safety net
**Goal:** quantify current performance and lock down behavior before changing code.

- Add an optional benchmark harness for `PacketDecoder`, `PressureCurve::evaluate`, and `VirtualStylus::handleAccessoryEventData` (using the existing fake-uinput from `tests/test_virtualstylus.cpp`; no root required).
- Capture baseline: `strace -c -f -e write` on the desktop binary while drawing a known stroke over USB, Wi-Fi, and Bluetooth; record syscall count per 1000 packets and p50/p99 inter-frame interval.
- Capture Android baseline: `Perfetto` trace of `onTouch` duration and `GC`/monitor events during a 240 Hz stylus stroke on the target tablet.
- Record golden vectors for the 22-byte wire format, `PressureCurve::fromString`/`toString`/`evaluate`, `StylusTilt`, and HMAC proof using current code (commit as JSON fixtures in `inkbridge-rust/core/tests/fixtures/`).
- Set up Rust toolchain docs: `rustup`, `cbindgen`, `cargo-ndk`, NDK version matching `compileSdk = 34`.
- **Exit gate:** baseline numbers committed in `docs/PERFORMANCE_BASELINE.md`; golden vectors generated; all existing QtTest + JUnit suites pass unchanged.

### WP1 — Shared `wire.rs` + `crypto.rs` (no behavior change yet)
**Goal:** byte-identical protocol core used by both sides in tests.

- Implement `PenPacket`, `PacketDecoder`, heartbeat, tablet-size detection; port `tests/test_packetdecoder.cpp` cases (`survivesAnyReadSize`, `heartbeatIsNotAnEvent`, `tabletSizeIsNotAnEvent`) plus fuzz-style random chunk splits.
- Implement HMAC-SHA256 handshake v2 and 14-byte discovery probe; port `WifiHandshakeTest.kt` (`proofMatchesDesktop`) as Rust cross-check; verify against `wificlient.cpp:350-354` (`proof`) and `WifiHandshake.kt:54-58` (`mac`) golden vectors.
- **Files:** `inkbridge-rust/core/src/{wire,crypto}.rs`, tests + fixtures.
- **Exit gate:** `cargo test` green; 10,000 random chunk-boundary splits decode identically to C++; proof vectors match Kotlin/C++.

### WP2 — Desktop `pressure.rs` + `geometry.rs` + `stylus.rs` + `uinput.rs` + C ABI
**Goal:** replace the desktop per-event C++ path with one Rust frame + one syscall.

- Port `PressureCurve` (`soft`, `firm`, `fromSliders`, `movePoint`, `updateSlopes`, `evaluate`, `fromString`, `toString`) and build `PressureLut`. Compare all 4097 pressure inputs against `pressuretranslator.cpp`; assert ≤ 1 LSB difference.
- Port `Geometry` mapping including swap-axis, keep-proportions (`QSizeF::scaled(KeepAspectRatio)` semantics), clamping to target screen, and legacy stretched/fixed fallback.
- Port `StylusEngine` state machine: three-phase proximity protocol, 150 ms hover / 1500 ms stream timeouts, pen button mapping (`Eraser`/`RightClick`/`MiddleClick`/`Nothing`), `EC_KEY_STYLUS_MIDDLE`/`RIGHT` note in `constants.h:13-16`, `MSC_TIMESTAMP`, watchdog.
- Port `uinput.rs` setup + batched frame write; preserve exact `setup_abs` ranges and resolution values.
- Build `desktop-ffi` staticlib + generated `inkbridge.h`; link from `CMakeLists.txt` behind `option(USE_RUST_CORE ON)` initially.
- Replace `VirtualStylus::handleAccessoryEventData` body with a call to `ink_stylus_feed`; wire setters in `Backend`/`DisplayScreenTranslator`/`PressureTranslator` to C ABI; route `PacketDecoder::onEvent` → `ink_stylus_feed` (or feed raw bytes directly to Rust decoder in WP1 wiring).
- **Exit gate:** `ctest` green (all 4 suites), `strace -c` shows **1 `write` to `/dev/uinput` per normal frame** (down from 8–10), zero heap allocations on the hot path (`heaptrack`/`perf`), visual parity on X11 and Wayland including pen/eraser swap mid-stroke and watchdog lift.

### WP3 — Android native ring + JNI hot path
**Goal:** remove UI-thread trig, monitors, and per-packet JNI calls.

- Implement `ring.rs` with `PacketRingBufferTest.kt` semantics; test sequentially and with concurrent producer/consumer.
- Implement `stylus_tilt` + sample packing in `core` (`fn tilt_degrees(tilt_rad: f32, orientation_rad: f32) -> (i32, i32)`), golden-tested against `StylusTiltTest.kt`.
- Add `android` cdylib + JNI facade `NativeCore.kt`; wire `TouchListener` to call `NativeCore.onMotionEvent` once per event with batched historical samples; keep `TouchListener`'s palm rejection, active pointer tracking, Samsung action remapping (`:58-66`), and tablet-size packet (`:132-134`) in Kotlin (or port with JUnit parity tests).
- Route `UsbStreamService`, `BluetoothStreamService`, and `WifiPenServer` through the native ring (start with Kotlin `OutputStream` wrappers writing into a native ring handle, then move fd/socket ownership in WP4).
- Add Gradle integration (`cargo-ndk` task or prebuilt `.so` artifacts in `app/src/main/jniLibs/<abi>/`) for `arm64-v8a`, `armeabi-v7a`, `x86_64`; ProGuard/R8 keeps `NativeCore` JNI names.
- **Exit gate:** all `./gradlew test` (JUnit/Robolectric) pass; Perfetto shows no `onTouch` monitor contention and zero GC allocations on the sample path; packet stream byte-identical to Kotlin implementation on recorded `MotionEvent` traces; interop with unmodified desktop 1.1.1.

### WP4 — Transport unification and Rust-owned I/O (optional / incremental)
**Goal:** reduce copies and duplicated writer loops without destabilizing connectivity.

- **Desktop Wi-Fi:** move handshake + TCP read loop into Rust (`std::net::TcpStream`, `TcpListener`/`UDP` discovery), emitting Qt signals only for connection status/errors. Keep `QTcpSocket` fallback behind a feature flag until reconnect/discovery parity is proven (`wificlient.cpp` state machine: Waiting/Connecting/AwaitHello/AwaitResult/Streaming, `DRAWING_MS`, `PATTERN_MS`, `losesTabletWhileDrawing`).
- **Desktop USB:** keep `libusb` (via `rusb` or existing C++ `accessory.cpp:48`), feed raw bulk buffers to `ink_stylus_feed`; evaluate async transfer callbacks for latency only if measurements justify it.
- **Desktop Bluetooth:** keep `QBluetoothServer`, feed `QByteArray` to Rust decoder; remove the queued-signal hop from `bluetoothserver.cpp:161-174` → `backend.cpp:94` by calling `ink_stylus_feed` directly from `BluetoothServer::onDataReady` via a registered callback.
- **Android:** replace the three `OutputStream` writer loops with Rust transport threads owning the detached AOA fd, RFCOMM fd, and TCP socket; one heartbeat implementation (100 ms) in Rust.
- **Exit gate:** full 4-transport matrix passes reconnection, password rejection, heartbeat, and link-timeout tests; no regressions in `WifiDirectService`/`HomeWifiService` flows.

### WP5 — Cleanup, docs, and release
- Delete dead files D12 (`hid.cpp`, `log.c`, `log.h`, `error.c`, `error.h`, `filepermissionvalidator.*` if unused, `parseAccessoryEventDataLine`), and remove `DisplayScreenTranslator` / `PressureTranslator` C++ shims once nothing calls them.
- Update `README.md` Architecture section, `CMakeLists.txt` build prerequisites, `INSTALL.sh`/`PKGBUILD` if a Rust binary is required, and `.github` CI to build/test Rust + C++ + Android.
- Update `RELEASE_NOTES.md`: protocol unchanged, so mixed-version 1.1.x ↔ new app remains compatible.
- **Exit gate:** fresh clone builds on Ubuntu/Debian/Fedora and Android API 24+; CI green; benchmark report committed.

---

## 5. Roadmap (phased, with go/no-go gates)

Phases are sequential in dependency, but WP0 documentation and CI setup can overlap with WP1. Effort estimates are for one developer familiar with both codebases; treat them as relative sizing, not calendar commitments.

| Phase | Work packages | Approx. effort | Deliverable | Go/no-go gate |
|---|---|---|---|---|
| **Phase 0 — Measure & freeze** | WP0 | 1–2 days | Baseline perf report + golden vectors + Rust/CI scaffolding | All existing tests pass; baseline shows enough headroom in D1/D2/A1–A4 to justify the work |
| **Phase 1 — Protocol core** | WP1 | 3–4 days | `inkbridge-core` with `wire` + `crypto`, 100% golden-vector parity | 10k chunk-boundary fuzz + HMAC vectors match C++/Kotlin |
| **Phase 2 — Desktop hot path** | WP2 | 1–2 weeks | Rust `StylusEngine` + C ABI linked into CMake; C++ `VirtualStylus` becomes a thin adapter | `ctest` green; 1 uinput `write`/frame; no SYN_DROPPED on X11/Wayland; p99 frame time improved |
| **Phase 3 — Android hot path** | WP3 | 1–2 weeks | Lock-free ring + JNI native core wired into `TouchListener` and streams | JUnit green; no UI-thread monitor/GC on sample path; byte-identical packets; USB/Wi-Fi/BT interop with desktop 1.1.1 |
| **Phase 4 — Transport unification** | WP4 | 1–2 weeks | Rust-owned writers/loops where beneficial; dead code removed | Full transport × reconnect matrix green; no latency regression vs Phase 2/3 |
| **Phase 5 — Release hardening** | WP5 | 2–4 days | Docs, CI, packaging, optional Rust build flag removed/ stabilized | Fresh-clone builds; CI green |

**Minimum viable stop point:** after **Phase 3**. At that point both hot paths are Rust, the wire protocol is unified, and the largest measurable wins (D1–D7, A1–A4) are captured. Phase 4 is optimization of secondary remaining copies.

**Rollback strategy:** keep `option(USE_RUST_CORE OFF)` in CMake and a `BuildConfig.USE_NATIVE_CORE` / feature flag in Kotlin until Phase 5, so a regression can be isolated to either side without reverting the whole tree.

---

## 6. Compatibility and test matrix

### 6.1 Existing suites to preserve (do not weaken)

| Suite | File | Covers |
|---|---|---|
| Desktop | `tests/test_packetdecoder.cpp` | framing across arbitrary read sizes, heartbeat, tablet-size |
| Desktop | `tests/test_pressurecurve.cpp` | default/presets, first/last point clamps, monotonicity, serialization |
| Desktop | `tests/test_virtualstylus.cpp` | fake uinput state map, tool swaps, proximity protocol |
| Desktop | `tests/test_wificlient.cpp` | fake tablet, handshake, direct/search addressing, reconnect |
| Android | `test/.../PacketRingBufferTest.kt` | wrap-around, overflow eviction semantics, button-held moves |
| Android | `test/.../TouchListenerTest.kt` | pointer tracking, palm rejection, batched history |
| Android | `test/.../StylusTiltTest.kt` | tilt/orientation → degree conversion |
| Android | `test/.../WifiHandshakeTest.kt`, `WifiDiscoveryResponderTest.kt`, `WifiPenServerTest.kt`, `HomeWifiServiceTest.kt`, `MainViewModelTest.kt`, `MainActivityTest.kt` | protocol, discovery, Wi-Fi state |

### 6.2 Interop matrix (required at Phase 3 and Phase 5)

| Android \ Desktop | Desktop 1.1.1 (C++) | Desktop w/ Rust core |
|---|---|---|
| Android 1.1.1 (Kotlin) | Baseline (known good) | **Must pass** |
| Android w/ Rust core | **Must pass** | **Must pass** |

Test all four transports in each supported cell: USB AOA, Home Wi-Fi, Wi-Fi Direct, Bluetooth. Exercise: pressure curve soft/linear/firm + custom, keep-proportions on/off, swap-axis on/off, pen button modes (eraser/right/middle/nothing), eraser barrel, hover→touch→hover, mid-stroke pen/eraser swap, cable pull / Wi-Fi drop watchdog lift, app restart without reinstall.

### 6.3 Golden vector fixtures

Commit JSON fixtures generated in WP0 for: 22-byte `PenPacket` encode/decode (all fields incl. negative tilt), heartbeat, tablet-size, pressure curve string round-trips and 4097 `getResultingPressure` outputs, `StylusTilt` degree outputs over sampled (tilt, orientation) pairs, and HMAC proof for fixed password/nonces. Both C++ and Rust test targets load the same fixtures.

---

## 7. Measurement protocol

**Desktop (Linux):**
```bash
# Syscall reduction (target: ~1 write to /dev/uinput per frame)
strace -c -f -e trace=write ./build/InkBridge

# CPU / allocation profile
perf record -g ./build/InkBridge
heaptrack ./build/InkBridge

# Frame timing: instrument ink_stylus_feed with CLOCK_MONOTONIC_RAW;
# export a histogram of (now - last_feed) and (feed duration)
```
Success criteria (relative to WP0 baseline, same tablet/test stroke): ≥ 5× fewer `write` syscalls to `/dev/uinput`; zero heap allocations in `ink_stylus_feed`; p99 `ink_stylus_feed` duration < 100 µs (target, to be validated against baseline); no increase in dropped packets or `SYN_DROPPED`.

**Android:**
```bash
./gradlew test                     # JVM unit tests
./gradlew connectedAndroidTest     # on-device tests if available
# Perfetto: trace onTouch duration, native onMotionEvent duration, GC events,
# and scheduler wakeups of the writer thread during a 240 Hz stylus stroke
```
Success criteria: `onTouch` allocates 0 bytes on the sample path; no `synchronized` blocking in `TouchListener`/`PacketRingBuffer`; p99 `onTouch` duration reduced and tail jitter (max − p50) reduced versus baseline.

**Correctness regression check:** compare recorded raw packet streams (produced by old Kotlin `TouchListener` vs Rust JNI on the same replayed `MotionEvent` trace) byte-for-byte for x/y/pressure/tiltX/tiltY/action/toolType.

---

## 8. Risks and mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| `SYN_DROPPED` / cursor freezes from an incorrect proximity sequence | High — breaks all input on the seat | Port the 3-phase sequence literally from `virtualstylus.cpp:180-239`; keep `tests/test_virtualstylus.cpp` as an exact frame-sequence oracle; gate Phase 2 on X11 + Wayland manual testing |
| Qt 5 event-loop thread affinity for Wi-Fi/Bluetooth | Medium — signals crossing threads | In WP2/3, only replace the sink (`m_stylus`), not the Qt socket classes; defer transport changes to WP4 with feature flags |
| Android NDK / Gradle integration fragility (AGP, ABI filters, R8) | Medium — build breakage | Start with prebuilt `.so` via `cargo-ndk`; add a Gradle task that builds Rust before `preBuild`; keep `minSdk = 24` compatibility; keep `NativeCore` symbols in `proguard-rules.pro` |
| APK size increase from 3 ABIs + Rust std | Low–Medium | `opt-level="z"`, `lto="thin"`, `panic="abort"`, `strip="symbols"` for release; measure delta against the current APK |
| Pressure LUT quantization differs by 1 LSB from C++ | Low | Assert ≤ 1 LSB in WP2 tests; if exact parity is required, evaluate the same `f64` Hermite formula once per `set_curve` into the LUT (no per-event cost) |
| Wire protocol drift between Kotlin and C++ | Medium (existing risk) | Single `wire.rs`/`crypto.rs` source of truth + shared golden vectors in CI |
| Loss of `qDebug`/`qWarning` diagnostics in Rust hot path | Low | Emit structured errors through C ABI status codes / `log::warn!` with a registered Rust log callback into `qWarning` |
| Rust toolchain requirement for distributors | Medium | Until Phase 5, Rust is optional (`USE_RUST_CORE=OFF` falls back to current C++ path); document both in `README.md` |
| AGPL license compliance for vendored crates | Medium | Prefer MIT/Apache-2.0 crates (`libc`, `hmac`, `sha2`, `jni`, `cbindgen`); include license notices in `LICENSE`/packaging |

---

## 9. File-level disposition appendix

| File | Action | Phase | Notes |
|---|---|---|---|
| `inkbridge-desktop/virtualstylus.cpp`, `.h` | **Rewrite hot path** → thin C++ adapter | WP2 | Keep Qt signal `tabletSizeChanged()` and setters |
| `inkbridge-desktop/uinput.c`, `.h` | **Replace** with `core/src/uinput.rs` | WP2 | Preserve exact `setup_abs` parameters |
| `inkbridge-desktop/pressuretranslator.cpp`, `.h` | **Replace** with `core/src/pressure.rs` | WP2 | Keep `PressureCurve` serialization format |
| `inkbridge-desktop/displayscreentranslator.cpp`, `.h` | **Replace** with `core/src/geometry.rs` | WP2 | Legacy stretched/fixed fallback |
| `inkbridge-desktop/packetdecoder.cpp`, `.h` | **Replace** with `core/src/wire.rs` | WP1/2 | Keep `tests/test_packetdecoder.cpp` |
| `inkbridge-desktop/error.c`, `.h`, `log.c`, `.h` | **Delete** | WP5 | Legacy C, `log.c` references nonexistent `log.rs` |
| `inkbridge-desktop/hid.cpp`, `.h` | **Delete** | WP5 | Dead legacy HID code, not in `CMakeLists.txt` |
| `inkbridge-desktop/filepermissionvalidator.cpp`, `.h` | **Delete if unused** | WP5 | Not in `CMakeLists.txt`; verify no references |
| `inkbridge-desktop/accessory.cpp`, `linux-adk.cpp`, `backend.cpp`, `wificlient.cpp`, `bluetoothserver.cpp` | **Adapt** (call Rust ABI) | WP2/4 | Keep libusb/Qt sockets and state machines initially |
| `inkbridge-desktop/CMakeLists.txt` | **Extend** | WP2 | Add `USE_RUST_CORE` option + `add_subdirectory(inkbridge-rust)` |
| `inkbridge-android/.../TouchListener.kt`, `StylusTilt.kt` | **Rewrite hot path** → JNI | WP3 | Keep action mapping + palm rejection rules |
| `inkbridge-android/.../PacketRingBuffer.kt` | **Replace** with `core/src/ring.rs` | WP3 | Keep eviction semantics from tests |
| `inkbridge-android/.../UsbStreamService.kt`, `BluetoothStreamService.kt`, `WifiPenServer.kt` | **Adapt**, then **replace writers** | WP3/4 | Native ring first, native fds in WP4 |
| `inkbridge-android/.../WifiHandshake.kt`, `WifiDiscoveryResponder.kt` | **Replace** with `core/src/crypto.rs` | WP1/4 | Only after golden-vector parity |
| `inkbridge-android/app/build.gradle.kts`, `proguard-rules.pro` | **Extend** | WP3 | `jniLibs`, `cargo-ndk`, keep JNI symbols |
| `README.md`, `RELEASE_NOTES.md`, `INSTALL.sh`, `PKGBUILD`, `.github/` | **Update** | WP5 | Document Rust prerequisites & optional flag |
