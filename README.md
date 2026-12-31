# StylusBridge

A low-latency Android-to-Linux stylus bridge built on a shared Rust core — an evolution of [InkBridge](https://github.com/dagaza/InkBridge).

StylusBridge rethinks the input pipeline around a zero-allocation Rust core shared by the Android sender and the Linux desktop receiver, so that raw pen motion, pressure, and tilt reach applications with minimal jitter. The project is also being designed for a **dedicated native canvas** that will be integrated later, rather than bolting features onto a generic tablet-mapping layer.

## Goals

- **Low, consistent latency:** no per-sample heap allocations, no UI-thread lock contention, and one batched `uinput` frame per packet on Linux.
- **One protocol core:** a single Rust implementation of the wire format, pressure curve, geometry mapping, and Wi-Fi handshake shared by both platforms.
- **Platform-native edges:** Kotlin/Compose on Android, Qt/QML + `libusb` on Linux, Rust in between.
- **Canvas-ready architecture:** a clean input/packet API that a purpose-built native canvas can consume directly.

## Status

Early design phase. See [`docs/RUST_REWRITE_PLAN.md`](docs/RUST_REWRITE_PLAN.md) for the full bottleneck analysis, target architecture, work packages, roadmap, test matrix, and measurement protocol derived from the InkBridge codebase.

## License

AGPL-3.0-or-later — see [LICENSE](LICENSE).
