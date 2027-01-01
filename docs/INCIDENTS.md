# Incident Notes

Concrete failures found while bringing up the Android + Linux desktop build on hardware, with the evidence and fixes. See `docs/PRODUCTION_SAFETY.md` for the general practices these incidents produced.

**Environment:** Samsung SM-S928B (arm64-v8a, Android 17), Fedora 44 host (KDE Plasma Wayland), USB connected, debug APK installed via adb.

## 1. "No USB Device Found." while connected via adb

**Symptom:** the desktop app auto-connect loop kept sending the AOA handshake, but the Android app showed `No USB Device Found.` and stayed on the dashboard.

**Evidence:**
- `adb logcat` on the phone showed repeated:
  ```
  UsbDeviceManager: startAccessoryMode()
  UsbDeviceManagerJNI: could not open /dev/usb_accessory
  UsbDeviceManager: mAccessoryStrings is null
  ```
- Earlier in the day the same phone had completed an accessory session (`USB_ACCESSORY_HANDSHAKE` / `USB_ACCESSORY_ATTACHED`).
- Force-stopping the StylusBridge app did not clear the failure; after a phone reboot the next AOA handshake succeeded immediately (`18d1:2d01 Google Inc. Android Open Accessory device`).

**Cause:** Linux `f_accessory` allows only one opener of `/dev/usb_accessory` (`atomic_xchg(&dev->open_excl, 1)` returns `-EBUSY` for a second open). A stale accessory holder from the previous accessory session was still open, so Android's `UsbDeviceManager` could not read the AOA strings and never switched USB functions to `accessory`. USB debugging/adb itself was not the problem — adb remained connected throughout (`accessory + ADB`).

**Fix:** reboot the phone to release the stale exclusive holder, then reconnect. With the app in the foreground, the desktop handshake succeeded and Android logged `USB Stream Opened Successfully`.

**Troubleshooting checklist:**
1. Confirm the host sees the phone and adb is enabled.
2. `adb logcat | grep -E "UsbDeviceManager|usb_accessory"` — look for `could not open /dev/usb_accessory`.
3. `adb shell dumpsys usb | grep -i accessory` and check whether `current_functions=ACCESSORY` is actually active.
4. If the exclusive open is stuck, reboot the phone (force-stopping the app is not always enough if another process holds the fd).
5. After the switch, `lsusb` should show `18d1:2d00`/`18d1:2d01` (AOA), not `04e8:...` MTP mode.

## 2. Native library silently failed to load on Android

**Symptom:** the UI connected over USB, but the app was running the Kotlin fallback transport thread instead of the Rust transport. Desktop received heartbeats but touch handling appeared broken during testing.

**Evidence:**
- `adb logcat` from `nativeloader`:
  ```
  dlopen failed: cannot locate symbol "__errno_location" referenced by ".../lib/arm64-v8a/libstylusbridge_core.so"
  ```
- `NativeCore` catches `UnsatisfiedLinkError` and silently sets `loaded = false`, so the APK continued to work through the Kotlin fallback.
- `cargo check --target x86_64-linux-android` and the Gradle APK build both passed; the failure only occurs when the device linker loads the `.so`.

**Cause:** `__errno_location` is a glibc symbol, not available in Android bionic. Raw `extern "C" { fn __errno_location() }` declarations in `uinput.rs`, `transport.rs`, and `wifi.rs` resolved on Linux desktop but left an unresolved undefined symbol in the Android `.so`.

**Fix:** replaced raw errno access with `std::io::Error::last_os_error().raw_os_error()` in `uinput.rs`, `transport.rs`, and `wifi.rs`; rebuilt the arm64 `.so` and APK; reinstalled. After restart, the app showed the native `stylusbridge-transport-writer` thread and no `dlopen failed` log.

**Prevention:**
- After cross-compiling for Android, inspect undefined symbols against bionic:
  ```bash
  $NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-readelf -Ws \
      target/aarch64-linux-android/release/libstylusbridge_core.so | grep ' UND '
  ```
  All symbols should be `@LIBC` from bionic (or std's own runtime symbols); reject glibc-only names such as `__errno_location`.
- Always install and launch the APK on a device/emulator when JNI/native code changes; host JVM tests exercise the Kotlin fallback, not `dlopen`.
- Log native load failures in `NativeCore` instead of falling back silently, and check:
  ```bash
  adb logcat -d | grep -E "dlopen failed.*stylusbridge|nativeloader.*stylusbridge"
  adb shell "run-as com.stylusbridge sh -c 'for t in /proc/\$(pidof com.stylusbridge)/task/*/comm; do cat \$t; done'"
  ```
  The native transport thread name starts with `stylusbridge-transport`.

## 3. Finger input does not move the desktop cursor (stylus works)

**Symptom:** the stylus moved the pointer, but finger drags did not. The Android UI was on the `StylusBridge Active (Touch to Draw)` screen and the desktop received stylus frames.

**Evidence:**
- `adb shell run-as com.stylusbridge cat shared_prefs/settings.xml` contained `<boolean name="stylus_only" value="true" />`.
- `TouchListener.isAllowed()` filters `MotionEvent.TOOL_TYPE_FINGER` when `stylusOnly` is true.
- After toggling **Stylus Only** off in the dashboard (top-right icon, content description `Stylus Only Mode` -> `Touch & Stylus Mode`) and reconnecting USB:
  - a finger swipe produced 102 uinput frames with `BTN_TOUCH=1` and tilt 0;
  - the desktop pointer moved (verified with a fullscreen pointer-coordinate overlay: `(962, 388)` -> `(1053, 299)`).

**Cause:** persisted user preference, not a transport bug: **Stylus Only** was enabled from an earlier session.

**Fix / guidance:** tap the top-right **Stylus Only** toggle on the Android dashboard to switch between modes; the setting is stored in `shared_prefs/settings.xml` as `stylus_only`. **Current default is Stylus Only (`true`): in that mode only stylus/eraser events are forwarded, and finger touches are ignored.**

**Diagnostics:**
- Check the preference with `adb shell run-as com.stylusbridge cat shared_prefs/settings.xml`.
- Confirm desktop uinput writes respond to input with `grep syscw /proc/$(pgrep -f '^/home/.*/StylusBridge$')/io`, or temporarily read frames with a `LD_PRELOAD` write interceptor.
- Verify Android `MotionEvent` delivery with `adb logcat | grep -E "Delivering touch|ViewPostIme"`.
