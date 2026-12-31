//! Wire format shared by the Android sender and Linux desktop receiver.
//!
//! Binary layout (22 bytes, little-endian), identical to InkBridge's `PenPacket`:
//! `[1B toolType] [1B action] [4B x] [4B y] [4B pressure] [4B tiltX] [4B tiltY]`
//!
//! A packet of 22 `0x7F` bytes is an idle heartbeat. `toolType == 100` carries
//! the tablet's drawing area in `x`/`y` instead of a pen event.

pub const PACKET_SIZE: usize = 22;
pub const HEARTBEAT_BYTE: u8 = 127;
pub const TABLET_SIZE_TOOL_TYPE: u8 = 100;
pub const TABLET_SIZE_ACTION: u8 = 64;
pub const BUTTON_FLAG: u8 = 32;
pub const PRESSURE_SCALE: f32 = 4096.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PenPacket {
    pub tool_type: u8,
    pub action: u8,
    pub x: i32,
    pub y: i32,
    pub pressure: i32,
    pub tilt_x: i32,
    pub tilt_y: i32,
}

impl PenPacket {
    pub const HEARTBEAT: [u8; PACKET_SIZE] = [HEARTBEAT_BYTE; PACKET_SIZE];

    #[inline]
    pub fn to_bytes(self) -> [u8; PACKET_SIZE] {
        let mut out = [0u8; PACKET_SIZE];
        out[0] = self.tool_type;
        out[1] = self.action;
        out[2..6].copy_from_slice(&self.x.to_le_bytes());
        out[6..10].copy_from_slice(&self.y.to_le_bytes());
        out[10..14].copy_from_slice(&self.pressure.to_le_bytes());
        out[14..18].copy_from_slice(&self.tilt_x.to_le_bytes());
        out[18..22].copy_from_slice(&self.tilt_y.to_le_bytes());
        out
    }

    #[inline]
    pub fn from_bytes(raw: &[u8; PACKET_SIZE]) -> Self {
        Self {
            tool_type: raw[0],
            action: raw[1],
            x: i32::from_le_bytes([raw[2], raw[3], raw[4], raw[5]]),
            y: i32::from_le_bytes([raw[6], raw[7], raw[8], raw[9]]),
            pressure: i32::from_le_bytes([raw[10], raw[11], raw[12], raw[13]]),
            tilt_x: i32::from_le_bytes([raw[14], raw[15], raw[16], raw[17]]),
            tilt_y: i32::from_le_bytes([raw[18], raw[19], raw[20], raw[21]]),
        }
    }

    #[inline]
    pub fn is_heartbeat(raw: &[u8; PACKET_SIZE]) -> bool {
        raw.iter().all(|&b| b == HEARTBEAT_BYTE)
    }

    #[inline]
    pub fn tablet_size(width: i32, height: i32) -> Self {
        Self {
            tool_type: TABLET_SIZE_TOOL_TYPE,
            action: TABLET_SIZE_ACTION,
            x: width,
            y: height,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PenEvent {
    pub tool_type: u8,
    pub action: u8,
    pub pressure: f32,
    pub x: i32,
    pub y: i32,
    pub tilt_x: i32,
    pub tilt_y: i32,
}

impl From<PenPacket> for PenEvent {
    #[inline]
    fn from(p: PenPacket) -> Self {
        Self {
            tool_type: p.tool_type,
            action: p.action,
            pressure: p.pressure as f32 / PRESSURE_SCALE,
            x: p.x,
            y: p.y,
            tilt_x: p.tilt_x,
            tilt_y: p.tilt_y,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Decoded {
    Event(PenEvent),
    Heartbeat,
    TabletSize { width: i32, height: i32 },
}

/// Streaming decoder for TCP / RFCOMM / USB byte streams, where a read may end
/// mid-packet. The unfinished tail is carried into the next `feed` call so that
/// every later packet stays aligned. No heap allocation.
pub struct PacketDecoder {
    pending: [u8; PACKET_SIZE],
    pending_len: usize,
    event_count: u32,
}

impl Default for PacketDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl PacketDecoder {
    pub fn new() -> Self {
        Self {
            pending: [0u8; PACKET_SIZE],
            pending_len: 0,
            event_count: 0,
        }
    }

    pub fn reset(&mut self) {
        self.pending_len = 0;
    }

    pub fn event_count(&self) -> u32 {
        self.event_count
    }

    pub fn feed<F: FnMut(Decoded)>(&mut self, mut data: &[u8], mut on_decoded: F) {
        if self.pending_len > 0 {
            let take = (PACKET_SIZE - self.pending_len).min(data.len());
            self.pending[self.pending_len..self.pending_len + take].copy_from_slice(&data[..take]);
            self.pending_len += take;
            data = &data[take..];
            if self.pending_len < PACKET_SIZE {
                return;
            }
            self.pending_len = 0;
            if let Some(decoded) = decode_raw(&self.pending) {
                if matches!(decoded, Decoded::Event(_)) {
                    self.event_count += 1;
                }
                on_decoded(decoded);
            }
        }

        while data.len() >= PACKET_SIZE {
            let raw: &[u8; PACKET_SIZE] = data[..PACKET_SIZE].try_into().unwrap();
            if let Some(decoded) = decode_raw(raw) {
                if matches!(decoded, Decoded::Event(_)) {
                    self.event_count += 1;
                }
                on_decoded(decoded);
            }
            data = &data[PACKET_SIZE..];
        }

        if !data.is_empty() {
            self.pending[..data.len()].copy_from_slice(data);
            self.pending_len = data.len();
        }
    }
}

#[inline]
fn decode_raw(raw: &[u8; PACKET_SIZE]) -> Option<Decoded> {
    if PenPacket::is_heartbeat(raw) {
        return Some(Decoded::Heartbeat);
    }
    let packet = PenPacket::from_bytes(raw);
    if packet.tool_type == TABLET_SIZE_TOOL_TYPE {
        return Some(Decoded::TabletSize {
            width: packet.x,
            height: packet.y,
        });
    }
    Some(Decoded::Event(PenEvent::from(packet)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_event() -> PenPacket {
        PenPacket {
            tool_type: 2,
            action: 2,
            x: 1234,
            y: 5678,
            pressure: 2048,
            tilt_x: -30,
            tilt_y: 45,
        }
    }

    #[test]
    fn round_trip_packet() {
        let p = sample_event();
        assert_eq!(PenPacket::from_bytes(&p.to_bytes()), p);
    }

    #[test]
    fn decodes_every_chunk_split() {
        let mut stream = Vec::new();
        stream.extend_from_slice(&sample_event().to_bytes());
        stream.extend_from_slice(&PenPacket::HEARTBEAT);
        stream.extend_from_slice(&PenPacket::tablet_size(2560, 1600).to_bytes());
        stream.extend_from_slice(&sample_event().to_bytes());

        for step in 1..=stream.len() {
            let mut decoder = PacketDecoder::new();
            let mut out = Vec::new();
            for chunk in stream.chunks(step) {
                decoder.feed(chunk, |d| out.push(d));
            }
            assert_eq!(out.len(), 4, "step = {step}");
            assert_eq!(out[0], Decoded::Event(PenEvent::from(sample_event())));
            assert_eq!(out[1], Decoded::Heartbeat);
            assert_eq!(
                out[2],
                Decoded::TabletSize {
                    width: 2560,
                    height: 1600
                }
            );
            assert_eq!(out[3], Decoded::Event(PenEvent::from(sample_event())));
            assert_eq!(decoder.event_count(), 2);
        }
    }

    #[test]
    fn reset_discards_partial_packet() {
        let mut decoder = PacketDecoder::new();
        let mut out = Vec::new();
        decoder.feed(&sample_event().to_bytes()[..7], |d| out.push(d));
        decoder.reset();
        decoder.feed(&sample_event().to_bytes()[7..], |d| out.push(d));
        assert!(out.is_empty());
    }
}
