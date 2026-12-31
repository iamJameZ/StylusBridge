//! Shared input core for StylusBridge.
//!
//! This crate is dependency-free (std only) so it builds offline for Linux
//! (`staticlib`, linked into the Qt desktop client) and Android NDK (`cdylib`,
//! loaded via JNI by the Kotlin app).
//!
//! Modules:
//! - `wire`: 22-byte `PenPacket`, streaming decoder, heartbeat / tablet-size
//! - `crypto`: SHA-256 / HMAC-SHA256 Wi-Fi handshake v2 and discovery probe
//! - `pressure`: monotone cubic pressure curve + precomputed 4097-entry LUT
//! - `geometry`: cached multi-monitor / keep-proportions / swap-axis mapping
//! - `ring`: fixed-capacity packet queue with drop-oldest-move eviction
//! - `stylus`: stylus state machine and batched `uinput` frame builder
//! - `uinput`: Linux virtual digitizer ioctl setup and single-write frame flush
//! - `ffi`: C ABI for the C++ desktop client
//! - `android`: JNI ABI, tilt math, packet packing and native ring for Android

pub mod android;
pub mod crypto;
pub mod ffi;
pub mod geometry;
pub mod pressure;
pub mod ring;
pub mod stylus;
pub mod transport;
pub mod uinput;
pub mod wifi;
pub mod wire;

// JNI bindings live in `android::jni_bindings` (gated on target_os = "android").
