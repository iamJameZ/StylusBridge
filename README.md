# StylusBridge

A low-latency Android-to-Linux stylus bridge built on a shared Rust core — an evolution of [InkBridge](https://github.com/dagaza/InkBridge).

StylusBridge moves the per-sample input pipeline into a dependency-free Rust crate shared by both platforms:

- **Android (Kotlin/Compose):** captures `MotionEvent` batches (including historical samples) and hands them to the native core through one JNI call per event. Tilt trigonometry, coordinate scaling, 22-byte packet packing, and the drop-oldest-move packet ring all run in Rust.
- **Linux desktop (C++20/Qt 5/QML):** feeds raw USB AOA / TCP / RFCOMM bytes to the same Rust core, which decodes packets, applies the pressure curve and screen geometry, maintains the kernel proximity state machine, and writes a complete `uinput` frame in **one** `write()` syscall (down from 8–10 per sample in InkBridge).

The wire protocol, Wi-Fi handshake v2, and Android Open Accessory identity are kept compatible with InkBridge 1.1.x, so both apps interoperate during the transition.

The project also includes an optional **native canvas companion** built from a pinned `excalidraw-rs` fork (see [Native Canvas](#native-canvas-optional)).

## Layout

```
stylusbridge-core/       Shared Rust crate (std only, no external crates on Linux)
├── src/wire.rs          22-byte PenPacket, streaming PacketDecoder
├── src/crypto.rs        SHA-256 / HMAC-SHA256 handshake v2, discovery probe
├── src/pressure.rs      Fritsch-Carlson pressure curve + 4097-entry LUT
├── src/geometry.rs      Cached multi-monitor / keep-proportions / swap-axis mapping
├── src/ring.rs          Fixed-capacity queue with drop-oldest-move eviction
├── src/stylus.rs        Stylus state machine + batched uinput frame builder
├── src/uinput.rs        Linux /dev/uinput setup and single-write flush
├── src/transport.rs     Shared fd/stream writer + heartbeat + link-timeout reader
├── src/wifi.rs          Rust-owned Wi-Fi discovery, handshake v2 and stream loop
├── src/ffi.rs           C ABI for the desktop client (inkbridge.h)
└── src/android.rs       JNI ABI + tilt math + packet packing + transport registry

stylusbridge-desktop/    Qt 5 / C++20 Linux client (CMake, optional USE_RUST_CORE)
stylusbridge-android/    Kotlin / Compose Android client (Gradle, JNI)
docs/RUST_REWRITE_PLAN.md  Full bottleneck analysis, work packages, and roadmap
```

## Building the Linux desktop client

Requires Qt 5.15 (Quick, Qml, Core, Gui, Svg, Widgets, Network, Bluetooth), `libusb-1.0`, CMake 3.16+, a C++20 compiler, and Rust (for the core).

```bash
cd stylusbridge-desktop
cmake -B build -DCMAKE_BUILD_TYPE=Release
cmake --build build -j
ctest --test-dir build --output-on-failure
```

Pass `-DUSE_RUST_CORE=OFF` to build the original C++ hot path without Rust.
Pass `-DUSE_RUST_WIFI=OFF` to keep the Qt Wi-Fi socket transport instead of the Rust
transport (requires `USE_RUST_CORE=ON`).

## Native Canvas (optional)

`-DENABLE_NATIVE_CANVAS=ON` builds and installs the pinned native
[`excalidraw-rs`](https://github.com/Venom-a/excalidraw-rs) companion
(`stylusbridge-desktop/third_party/excalidraw-rs`, commit
`e523854482ce194644bed618f214ee82a2483775`). The Qt sidebar then shows **Open
Native Canvas**; pen input keeps flowing through `/dev/uinput` for tablet mode
while the Rust core also sends pressure-aware `InkPenSample` frames over a
local Unix socket to the companion, with eraser/tool bridging, OS pointer
filtering, backpressure drops, and clean child lifecycle management.

The companion is MIT-licensed; its license and third-party notices are
installed under `share/doc/stylusbridge/licenses/`. See
[docs/NATIVE_CANVAS.md](docs/NATIVE_CANVAS.md) for architecture, IPC protocol,
fork patches, troubleshooting, and hardware acceptance status.

## Testing the Rust core

```bash
cd stylusbridge-core
cargo test
```

## Building the Android client

Requires Android SDK (compileSdk 34, minSdk 24) and, for the native library, `cargo-ndk` plus the Android NDK Rust targets:

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk
cd stylusbridge-android && ./gradlew test
```

`preBuild` invokes `cargo-ndk` when installed and writes `libstylusbridge_core.so` into `app/src/main/jniLibs/<abi>/`. Without `cargo-ndk`, host JVM unit tests use a Kotlin `PacketRingBuffer` fallback so they still run.

## License

AGPL-3.0-or-later — see [LICENSE](LICENSE).
