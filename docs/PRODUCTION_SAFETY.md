# Production Safety Guide

This document records the critical bug classes found during the Rust-core integration review and the practices/tests that prevent them from reaching production. Run the checks in [Testing methods](#testing-methods) before merging changes to the input hot paths.

## 1. Unsynchronized access to the C ABI handle

**Bug found:** `InkStylus` was exposed through an opaque pointer whose functions cast it to `&mut *handle`. On desktop, `ink_stylus_feed` is called from the USB/Wi-Fi/Bluetooth threads, `ink_stylus_watchdog_tick` from a dedicated watchdog thread, and setters from the Qt UI thread. Concurrent `&mut` aliasing is undefined behavior and races the `uinput` fd and stylus state.

**Avoid:**
- Every C ABI/JNI entry point that takes a handle must serialize through one internal `Mutex` (or an equivalent ownership/refcount design). Do not expose `&mut` state across FFI boundaries.
- Treat the C ABI as an untrusted boundary: null-check pointers, lock once at the entry point, and keep the critical section short.
- Keep the C++ contract documented: the caller must stop all threads before `ink_stylus_free`, while every operation on a live handle is thread-safe.

**Tests that catch it:**
- `stylusbridge-core/src/ffi.rs::tests::concurrent_ffi_calls_are_serialized` hammers feed/watchdog/setters from four threads.
- Run Rust tests under ThreadSanitizer when available (`RUSTFLAGS="-Zsanitizer=thread"` on a nightly toolchain) or use `cargo test` plus a stress loop.

## 2. Use-after-free during shutdown

**Bug found:** `Backend::~Backend()` called `ink_stylus_free()` before stopping the Wi-Fi thread and Bluetooth server. An in-flight transport callback could call `ink_stylus_feed` on freed memory.

**Avoid:**
- Shutdown order is: stop producers (USB capture, Wi-Fi QThread, Bluetooth server) -> stop watchdog -> free native handle -> delete UI mirrors.
- Clear global/borrowed pointers after stopping their owners (e.g. `setAccessoryRustStylus(nullptr)`).
- For new transports, register the producer thread in one place and stop it in the destructor before freeing the sink.

**Tests that catch it:**
- Build the desktop app with AddressSanitizer (`-DCMAKE_CXX_FLAGS="-fsanitize=address -g"`) and repeatedly toggle Wi-Fi/Bluetooth/USB while drawing, then close the app.
- Add a shutdown-under-load test that starts a fake producer thread feeding bytes and destroys the owner while feed calls are in flight.

## 3. Wrong byte-count / buffer accounting across native boundaries

**Bug found:** Android `nativeDrain` returned the full scratch array length instead of the number of bytes actually copied by the ring. With a full 256-packet scratch buffer, every drain wrote stale/zero bytes after the real packet, corrupting the wire stream.

**Avoid:**
- A drain/read API must return the exact byte count written, not the destination capacity. Preserve a count-returning method (`wait_for_data_and_drain_count`) and make boolean wrappers call it.
- Copy only `buf[..n]` back to Java; never copy the whole buffer.
- Write tests with a destination larger than the payload and assert the exact return value.

**Tests that catch it:**
- `stylusbridge-core/src/ring.rs` (`wait_timeout_returns_false_when_idle` asserts `PACKET_SIZE`).
- `stylusbridge-core/src/android.rs::tests::wait_reports_exact_drained_byte_count`.
- `stylusbridge-android/.../NativeCoreTest.kt::drainReturnsActualDrainedByteCount` (exercises the JNI path when the `.so` is present on a device, and the Kotlin fallback on the JVM).

## 4. Double-free / non-idempotent teardown

**Bug found:** `WifiPenServer.Session` is closed from both its reader and writer threads. Calling `NativeCore.destroy(handle)` twice freed the same Rust session twice; concurrent close while the writer was draining was a use-after-free.

**Avoid:**
- Teardown objects must be idempotent: use an `AtomicBoolean`/`compare_and_set` or equivalent once-only guard.
- Make native destroy tolerate duplicate or stale handles. The Android JNI bindings now keep live sessions in a global `Mutex<HashMap<handle, Arc<NativeSession>>>`; operations clone the `Arc` and destroy only removes from the map, so in-flight operations stay valid and repeated destroys are no-ops.
- For any handle-based API, test: destroy twice, use after destroy, and concurrent destroy with an active operation.

**Tests that catch it:**
- `NativeCoreTest.kt::destroyIsIdempotentAndInvalidatesHandle`.
- `WifiPenServerTest.kt::reportsClosedAndSilentConnections` / `reconnectingPcReplacesOldSessionQuietly` exercise reader/writer races; run them with the native `.so` installed on a device/emulator to cover the JNI path.
- On device, enable JNI checking (`adb shell setprop debug.checkjni 1`) and run connection churn.

## 5. Protocol and state-machine parity drift

**Bug found during the rewrite:** Rust tests initially encoded wrong behavior relative to the C++ oracle (e.g. `ACTION_UP` lifts touch but stays in proximity, first tool entry has no proximity-out sync, ring eviction order), and keep-proportions scaling used the wrong `QSizeF::scaled` direction.

**Avoid:**
- Treat the existing C++/Kotlin implementation as the oracle until a deliberate behavior change is approved.
- Share golden vectors across all three test suites (`stylusbridge-core/tests/fixtures/`): wire packets, heartbeat, tablet-size, pressure curve strings and all 4097 LUT values, tilt bit patterns, and HMAC proofs.
- Add frame/state tests ported directly from `test_virtualstylus.cpp`: pen-button modes, button-change release, eraser tool swap, swap-axis tilt, release, hover/watchdog timeouts.
- When changing a formula, update the fixture generator and regenerate from the oracle; never edit expected values by hand.

**Tests that catch it:**
- `stylusbridge-core/tests/golden_vectors.rs`
- `stylusbridge-desktop/tests/test_golden.cpp`
- `stylusbridge-android/.../GoldenVectorsTest.kt`
- Rust `stylus::tests` parity cases and the existing Qt/JUnit suites.

## 6. Floating-point and rounding differences across languages

**Bug found:** Kotlin's `Float.roundToInt()` uses `Math.round`, which rounds negative ties toward positive infinity, while Rust `f32::round()` rounds ties away from zero. Kotlin also promotes `Float` trig arguments to `double` before narrowing. The tilt math was aligned to the Kotlin sequence and golden vectors now cover bit-pattern inputs.

**Avoid:**
- Specify the exact precision, evaluation order, and tie-breaking rule when porting math between Kotlin/C++/Rust.
- Use bit-pattern fixture inputs (`f32::from_bits` / `Float.fromBits`) so decimal parsing cannot hide differences.
- For comparisons, use tolerances only where FP noise is expected; keep protocol-quantized outputs exact.

**Tests that catch it:** `tilt.txt` golden tests in Rust and Kotlin; `pressure.txt` LUT vectors in Rust and C++.

## 7. Hot-path allocation and fallback-path regressions

**Bug found:** The JNI `nativeOnMotionEvent` and `nativeDrain` allocated `Vec`s per call, and the Kotlin fallback constructed a new sink/`ByteBuffer` per `MotionEvent`.

**Avoid:**
- Use thread-local reusable scratch buffers in JNI bindings for array copies; reuse buffers in Kotlin fallback state.
- Keep the Kotlin fallback usable when `libstylusbridge_core.so` is absent (missing `cargo-ndk`/prebuilt libs), but benchmark it and keep its packet output byte-identical to native (`OutputStreamPacketSink` vs `encode_sample`).
- Measure with `cargo run --release --example bench` (Rust core, see `docs/PERFORMANCE_BASELINE.md`) and Perfetto/`heaptrack` on real targets.

**Tests that catch it:** benchmark harness; `NativeCoreTest` and existing fallback JUnit tests; Perfetto allocation/GC check on device.

## 8. Transport teardown and fd ownership

**Bug found during WP4:** Fingerprint ownership of every descriptor/stream crossing a language boundary. On Android, `ParcelFileDescriptor.fromSocket(socket)` shares the socket's fd; closing the PFD and the Socket can double-close, and passing the raw fd while a Java `Socket` finalizer still owns it can close a reused descriptor. RFCOMM `BluetoothSocket` exposes no public fd at all.

**Avoid:**
- For TCP fds, duplicate first (`ParcelFileDescriptor.dup(pfd.fileDescriptor)`), detach the duplicate for Rust, detach the original PFD wrapper, then close the Java `Socket` exactly once.
- For AOA usb fds, `detachFd()` transfers ownership; the Java side must not close the PFD afterwards.
- For `BluetoothSocket`, use the JNI `OutputStream` sink adapter instead of hidden-API fd extraction; close the socket to unblock in-flight writes, then stop/join the Rust transport.
- Rust transports own their fd and close it exactly once after both writer/reader threads join. `stop()` must be idempotent, serialize concurrent stops, and `shutdown()` the fd to wake blocked I/O.
- Test every transport with: write packets, idle heartbeat, peer silence timeout, double stop, stop while writing, and handle destroy while a waiter is blocked.

**Tests that catch it:** `transport::tests` (fd writer/heartbeat/reader/timeout/idempotent stop), `wifi::tests::discovery_handshake_and_streaming`, desktop `test_wificlient` in both `USE_RUST_WIFI=ON` and `OFF` modes, and Android `NativeCoreTest`.

## 9. JNI boundary validation

**Bug found/hardened:** Passing an invalid offset or a short Java array would have thrown a pending Java exception from JNI while Rust returned normally, surfacing as a crash on the caller thread.

**Avoid:**
- Validate array lengths/offsets with `env.get_array_length` before `get_*_array_region`/`set_*_array_region`; return a neutral value instead of leaving a pending JNI exception.
- Validate `count`/`width`/`height` and clamp/return early on invalid input.
- Keep `cargo check --target x86_64-linux-android` (or a real `cargo-ndk` build) in CI; host tests do not compile the `cfg(target_os = "android")` JNI module.

**Tests that catch it:** `cargo check --target x86_64-linux-android`; device/emulator JUnit tests with `NativeCoreTest`.

## 10. Android bionic symbol compatibility (native library load)

**Bug found:** `libstylusbridge_core.so` built and passed `cargo check`, but Android failed to load it with `dlopen failed: cannot locate symbol "__errno_location"` because `__errno_location` is a glibc symbol; bionic provides `__errno`. `NativeCore` caught `UnsatisfiedLinkError` silently and the app ran the Kotlin fallback. See `docs/INCIDENTS.md` for the full timeline.

**Avoid:**
- Prefer `std::io::Error::last_os_error()` over raw libc errno externs; if a platform symbol is needed, verify its name in bionic, not just host glibc.
- After cross-compiling, check the shared library's undefined symbols (`llvm-readelf -Ws ... | grep ' UND '`); any non-`@LIBC` symbol or glibc-only name is a load-time failure waiting on device.
- Do not rely on `cargo check` or host JVM tests for `cfg(target_os = "android")` JNI code; run an install-and-launch smoke test on a device/emulator.
- Surface `System.loadLibrary` failures with a log message instead of silently falling back, so the Kotlin fallback cannot mask a broken native build.

**Tests that catch it:** bionic undefined-symbol inspection, on-device `adb logcat` check for `dlopen failed.*stylusbridge`, and verifying the `stylusbridge-transport` native thread appears.

## 11. Native canvas callback and QProcess lifecycle

**Risk introduced by the native canvas companion:** `ink_stylus_set_canvas_sink`
invokes a C++ callback while the Rust core handle mutex is held; the Qt
companion is a `QProcess` child whose socket and state must be torn down in a
strict order.

**Rules:**
- The canvas callback must be O(1) and non-blocking: copy the 32-byte sample
  into a bounded lock-free ring and return. Never touch Qt objects, allocate,
  lock a Qt mutex, or wait for the socket inside the callback.
- Drain/encode the ring only on the Qt GUI thread; enforce the 64 KiB
  `bytesToWrite()` high-water mark and drop samples instead of blocking.
- Serialize the wire layout explicitly (little-endian fields; 32-byte struct
  with padding explicitly emitted) and `static_assert` size/offsetof.
- Register one sink callback guarded by the existing core mutex; unregister it
  (`ink_stylus_set_canvas_sink(handle, nullptr, nullptr)`) before stopping the
  companion or freeing the core.
- Shutdown order: unregister sink → stop producers → join watchdog → stop/terminate
  child (`CanvasLauncher::stop`) and close `QLocalServer`/remove socket →
  `ink_stylus_free` → delete mirrors. Disconnect Qt signals before destructor
  teardown to avoid re-entrant callbacks.
- If the transport drops mid-stroke (`release_pen`/watchdog lift), emit a
  `touching = false` sample so the companion releases the gesture; the
  companion also restores the previous tool on socket disconnect.
- Keep the OS-event filter inside the companion (drop OS pointer events on the
  canvas surface while the IPC link is active, using egui layer hit-testing so
  panels/home/dialogs remain mouse-usable; keep wheel/zoom events) so uinput
  and IPC never draw duplicate strokes.
- Wake the idle companion on socket data from a reader thread
  (`ctx.request_repaint()`); never rely on the window repainting on its own.
  Set `PR_SET_PDEATHSIG` in companion mode so parent death cannot orphan it.
- In companion mode, skip single-instance locks, AppImage helpers, and update
  checks so StylusBridge fully owns the child lifecycle.
- In Canvas mode suspend `/dev/uinput` (`ink_stylus_set_uinput_enabled(false)`)
  so pen input is exclusive to the whiteboard, and re-enable it on close,
  companion crash, failed launch, or before returning to tablet mode.

**Tests that catch it:** `stylusbridge-core` canvas sink tests (layout, exact
mapped values, null/unregister/idempotence, concurrent registration), desktop
`test_canvasipc` (wire bytes, handshake, pressure forwarding, backpressure drop,
missing-binary error), fork `tests/stylusbridge.rs` (IPC → freedraw pressure
round-trip and saved `.excalidraw`), plus ASan repeated open/close stress.

## Testing methods

Run all of these before landing hot-path changes:

```bash
# Rust core (unit + golden + concurrent FFI test)
cd stylusbridge-core
cargo test
cargo check --target x86_64-linux-android
cargo run --release --example bench

# Desktop C++ / CMake + CTest (Rust Wi-Fi, plus Qt Wi-Fi fallback)
cd ../stylusbridge-desktop
cmake -B build -DCMAKE_BUILD_TYPE=Release -DBUILD_TESTING=ON -DUSE_RUST_WIFI=ON
cmake --build build -j
ctest --test-dir build --output-on-failure

cmake -B build-wifioff -DCMAKE_BUILD_TYPE=Release -DBUILD_TESTING=ON \
      -DUSE_RUST_CORE=ON -DUSE_RUST_WIFI=OFF
cmake --build build-wifioff -j --target test_wificlient
./build-wifioff/tests/test_wificlient

# Android JVM tests (use a real JDK, not a JRE-only install)
cd ../stylusbridge-android
JAVA_HOME=/usr/lib/jvm/java-17-temurin-jdk ./gradlew test

# Optional sanitizer passes for lifecycle/concurrency bugs
RUSTFLAGS="-Zsanitizer=thread" cargo +nightly test      # Rust TSan (nightly)
cmake -B build-asan -DCMAKE_CXX_FLAGS="-fsanitize=address,undefined -g" \
      -DBUILD_TESTING=ON && cmake --build build-asan -j && ctest --test-dir build-asan

# Android native library bionic symbol check (after release cross-build)
llvm-readelf -Ws target/aarch64-linux-android/release/libstylusbridge_core.so \
    | grep ' UND '
# Every undefined symbol should come from bionic @LIBC, not glibc-only names.
```

Manual/device checks for JNI and native resources:
- Build with `cargo-ndk` so `jniLibs/<abi>/libstylusbridge_core.so` is packaged; otherwise the Kotlin fallback runs. Verify `NativeCore.loaded` behavior in both cases.
- On Android: Perfetto trace a 240 Hz stroke while toggling USB/Wi-Fi/Bluetooth; check for GC, monitor contention, and crashes when replacing/closing a Wi-Fi session.
- On Linux: `strace -c -f -e trace=write` while drawing and toggling transports; verify ~1 `write` per frame to `/dev/uinput` and no leaked/extra frames after disconnect.
- Stress script: loop connect -> stream 1000 packets -> disconnect -> reconnect for 50 iterations on each transport; run under ASan/TSan where possible.

## PR checklist

- [ ] Any new FFI/JNI handle is serialized and has an explicit owner/lifetime.
- [ ] Shutdown stops all producer threads before freeing native objects; teardown is idempotent.
- [ ] Any byte-count-returning API is tested for exact counts (partial payload, empty, timeout).
- [ ] Cross-language protocol/math changes include shared golden fixtures regenerated from an oracle.
- [ ] Hot-path code does not allocate per sample/event; fallback path remains functional.
- [ ] JNI array accesses validate bounds; Android target still compiles.
- [ ] Android `.so` undefined symbols are checked against bionic and the APK was smoke-tested on a device/emulator.
- [ ] Canvas sink callback stays non-blocking; sink unregistered before shutting down the companion or freeing the core.
- [ ] `cargo test`, CTest, fork `cargo test`, and `./gradlew test` pass.
