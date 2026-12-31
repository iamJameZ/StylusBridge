//! Linux `/dev/uinput` virtual digitizer setup and batched event writing.
//!
//! Replaces `uinput.c` + `send_uinput_event()`. The key performance difference:
//! a whole frame of `input_event` structs is written in **one** `write()` syscall
//! instead of one syscall per axis/key/event.

use std::ffi::{c_char, c_int, c_ulong, c_void, CString};
use std::mem::size_of;

const O_WRONLY: c_int = 1;
const O_NONBLOCK: c_int = 0x800;

const EV_SYN: u16 = 0x00;
const EV_KEY: u16 = 0x01;
const EV_ABS: u16 = 0x03;
const EV_MSC: u16 = 0x04;

const INPUT_PROP_DIRECT: c_int = 0x01;
const BUS_VIRTUAL: u16 = 0x06;
const MSC_TIMESTAMP: c_int = 0x05;

const BTN_TOOL_PEN: c_int = 0x140;
const BTN_TOOL_RUBBER: c_int = 0x141;
const BTN_TOUCH: c_int = 0x14a;
const BTN_STYLUS: c_int = 0x14b;
const BTN_STYLUS2: c_int = 0x14c;

const ABS_X: c_int = 0x00;
const ABS_Y: c_int = 0x01;
const ABS_PRESSURE: c_int = 0x18;
const ABS_TILT_X: c_int = 0x1a;
const ABS_TILT_Y: c_int = 0x1b;
const ABS_MAX_VAL: i32 = 65535;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct InputEvent {
    pub sec: i64,
    pub usec: i64,
    pub ev_type: u16,
    pub code: u16,
    pub value: i32,
}

impl InputEvent {
    #[inline]
    pub fn new(ev_type: u16, code: u16, value: i32) -> Self {
        Self {
            sec: 0,
            usec: 0,
            ev_type,
            code,
            value,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct AbsInfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct UinputAbsSetup {
    code: u16,
    _pad: u16,
    absinfo: AbsInfo,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct UinputId {
    bus_type: u16,
    vendor: u16,
    product: u16,
    version: u16,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct UinputSetup {
    id: UinputId,
    name: [c_char; 80],
    ff_effects_max: u32,
}

const fn iow(ty: u64, nr: u64, size: u64) -> c_ulong {
    ((1u64 << 30) | (size << 16) | (ty << 8) | nr) as c_ulong
}
const fn io(ty: u64, nr: u64) -> c_ulong {
    ((ty << 8) | nr) as c_ulong
}

const UI_DEV_CREATE: c_ulong = io(b'U' as u64, 1);
const UI_DEV_DESTROY: c_ulong = io(b'U' as u64, 2);
const UI_DEV_SETUP: c_ulong = iow(b'U' as u64, 3, size_of::<UinputSetup>() as u64);
const UI_ABS_SETUP: c_ulong = iow(b'U' as u64, 4, size_of::<UinputAbsSetup>() as u64);
const UI_SET_EVBIT: c_ulong = iow(b'U' as u64, 100, size_of::<c_int>() as u64);
const UI_SET_KEYBIT: c_ulong = iow(b'U' as u64, 101, size_of::<c_int>() as u64);
const UI_SET_ABSBIT: c_ulong = iow(b'U' as u64, 103, size_of::<c_int>() as u64);
const UI_SET_MSCBIT: c_ulong = iow(b'U' as u64, 104, size_of::<c_int>() as u64);
const UI_SET_PROPBIT: c_ulong = iow(b'U' as u64, 110, size_of::<c_int>() as u64);

extern "C" {
    fn open(path: *const c_char, flags: c_int, ...) -> c_int;
    fn close(fd: c_int) -> c_int;
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
    fn __errno_location() -> *mut c_int;
}

#[inline]
fn last_os_error() -> String {
    let code = unsafe { *__errno_location() };
    format!("OS error {code}")
}

unsafe fn ioctl_int(fd: c_int, request: c_ulong, value: c_int) -> Result<(), String> {
    if ioctl(fd, request, value) < 0 {
        return Err(last_os_error());
    }
    Ok(())
}

/// Owns the `/dev/uinput` file descriptor once initialized.
pub struct UinputWriter {
    fd: c_int,
}

impl Default for UinputWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl UinputWriter {
    pub fn new() -> Self {
        Self { fd: -1 }
    }

    pub fn is_ready(&self) -> bool {
        self.fd >= 0
    }

    pub fn fd(&self) -> c_int {
        self.fd
    }

    pub fn init(&mut self, name: &str) -> Result<(), String> {
        if self.fd >= 0 {
            return Ok(());
        }
        let c_name = CString::new(name).map_err(|_| "device name contains NUL".to_string())?;
        let path = CString::new("/dev/uinput").unwrap();
        let fd = unsafe { open(path.as_ptr(), O_WRONLY | O_NONBLOCK) };
        if fd < 0 {
            return Err(format!("Cannot open /dev/uinput: {}", last_os_error()));
        }

        let result = (|| -> Result<(), String> {
            unsafe {
                ioctl_int(fd, UI_SET_EVBIT, EV_SYN as c_int)?;
                ioctl_int(fd, UI_SET_EVBIT, EV_KEY as c_int)?;
                ioctl_int(fd, UI_SET_EVBIT, EV_MSC as c_int)?;
                ioctl_int(fd, UI_SET_EVBIT, EV_ABS as c_int)?;
                ioctl_int(fd, UI_SET_PROPBIT, INPUT_PROP_DIRECT)?;

                for key in [BTN_TOOL_PEN, BTN_TOOL_RUBBER, BTN_TOUCH, BTN_STYLUS, BTN_STYLUS2] {
                    ioctl_int(fd, UI_SET_KEYBIT, key)?;
                }
                ioctl_int(fd, UI_SET_MSCBIT, MSC_TIMESTAMP)?;

                let setup_abs = |code: c_int, min: i32, max: i32, res: i32| -> Result<(), String> {
                    ioctl_int(fd, UI_SET_ABSBIT, code)?;
                    let abs = UinputAbsSetup {
                        code: code as u16,
                        _pad: 0,
                        absinfo: AbsInfo {
                            value: 0,
                            minimum: min,
                            maximum: max,
                            fuzz: 0,
                            flat: 0,
                            resolution: res,
                        },
                    };
                    if ioctl(fd, UI_ABS_SETUP, &abs) < 0 {
                        return Err(last_os_error());
                    }
                    Ok(())
                };

                setup_abs(ABS_X, 0, ABS_MAX_VAL, 1)?;
                setup_abs(ABS_Y, 0, ABS_MAX_VAL, 1)?;
                setup_abs(ABS_PRESSURE, 0, ABS_MAX_VAL, 12)?;
                // Kernel tilt resolution is units per radian: 180/pi ≈ 57.
                setup_abs(ABS_TILT_X, -90, 90, 57)?;
                setup_abs(ABS_TILT_Y, -90, 90, 57)?;

                let mut setup = UinputSetup {
                    id: UinputId {
                        bus_type: BUS_VIRTUAL,
                        vendor: 0x1701,
                        product: 0x1701,
                        version: 1,
                    },
                    name: [0; 80],
                    ff_effects_max: 0,
                };
                let bytes = c_name.as_bytes();
                let copy_len = bytes.len().min(setup.name.len() - 1);
                for (dst, src) in setup.name.iter_mut().zip(bytes[..copy_len].iter()) {
                    *dst = *src as c_char;
                }
                if ioctl(fd, UI_DEV_SETUP, &setup) < 0 {
                    return Err(last_os_error());
                }
                if ioctl(fd, UI_DEV_CREATE) < 0 {
                    return Err(last_os_error());
                }
                Ok(())
            }
        })();

        match result {
            Ok(()) => {
                self.fd = fd;
                Ok(())
            }
            Err(e) => {
                unsafe { close(fd) };
                Err(e)
            }
        }
    }

    /// One syscall for the entire frame.
    #[inline]
    pub fn write_frame(&self, events: &[InputEvent]) -> Result<(), String> {
        if events.is_empty() || self.fd < 0 {
            return Ok(());
        }
        let written = unsafe {
            write(
                self.fd,
                events.as_ptr() as *const c_void,
                events.len() * size_of::<InputEvent>(),
            )
        };
        if written != (events.len() * size_of::<InputEvent>()) as isize {
            return Err(format!("error writing to /dev/uinput: {}", last_os_error()));
        }
        Ok(())
    }

    pub fn destroy(&mut self) {
        if self.fd >= 0 {
            unsafe {
                ioctl(self.fd, UI_DEV_DESTROY);
                close(self.fd);
            }
            self.fd = -1;
        }
    }
}

impl Drop for UinputWriter {
    fn drop(&mut self) {
        self.destroy();
    }
}

/// A composed frame of `input_event`s ready for a single `write()` call.
pub struct Frame {
    events: [InputEvent; Frame::MAX_EVENTS],
    len: usize,
}

impl Frame {
    pub const MAX_EVENTS: usize = 32;

    pub fn new() -> Self {
        Self {
            events: [InputEvent::new(0, 0, 0); Self::MAX_EVENTS],
            len: 0,
        }
    }

    #[inline]
    pub fn push(&mut self, ev_type: u16, code: u16, value: i32) {
        if self.len < Self::MAX_EVENTS {
            self.events[self.len] = InputEvent::new(ev_type, code, value);
            self.len += 1;
        }
    }

    #[inline]
    pub fn as_slice(&self) -> &[InputEvent] {
        &self.events[..self.len]
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }
}

impl Default for Frame {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ioctl_numbers_match_linux_uinput_h() {
        assert_eq!(UI_DEV_CREATE, 0x5501);
        assert_eq!(UI_DEV_DESTROY, 0x5502);
        assert_eq!(UI_DEV_SETUP, 0x405c5503);
        assert_eq!(UI_ABS_SETUP, 0x401c5504);
        assert_eq!(UI_SET_EVBIT, 0x40045564);
        assert_eq!(UI_SET_KEYBIT, 0x40045565);
        assert_eq!(UI_SET_ABSBIT, 0x40045567);
        assert_eq!(UI_SET_MSCBIT, 0x40045568);
        assert_eq!(UI_SET_PROPBIT, 0x4004556e);
        assert_eq!(size_of::<InputEvent>(), 24);
        assert_eq!(size_of::<UinputSetup>(), 92);
        assert_eq!(size_of::<UinputAbsSetup>(), 28);
    }

    #[test]
    fn frame_composition() {
        let mut frame = Frame::new();
        frame.push(EV_ABS, ABS_X as u16, 1234);
        frame.push(EV_SYN, 0, 0);
        assert_eq!(frame.len(), 2);
        assert_eq!(frame.as_slice()[0].code, ABS_X as u16);
        assert_eq!(frame.as_slice()[1].ev_type, EV_SYN);
    }
}
