//! Fixed-capacity packet queue with drop-oldest-move eviction.
//!
//! Replaces `PacketRingBuffer.kt` on Android and the duplicated Kotlin writer
//! queues. The lock is held only for in-memory copies of 22-byte packets,
//! never during stream I/O, so a stalled transport cannot block the UI thread.
//! Zero heap allocation after construction, no GC.

use std::sync::{Condvar, Mutex};
use std::time::Duration;

use crate::wire::{PenPacket, BUTTON_FLAG, PACKET_SIZE};

pub const DEFAULT_CAPACITY: usize = 256; // ~1 s at 240 Hz
const ACTION_MOVE: u8 = 2;
const ACTION_HOVER_MOVE: u8 = 7;

struct Inner<const N: usize> {
    slots: [PenPacket; N],
    head: usize,
    count: usize,
}

impl<const N: usize> Inner<N> {
    fn new() -> Self {
        Self {
            slots: [PenPacket::default(); N],
            head: 0,
            count: 0,
        }
    }

    #[inline]
    fn position(&self, index: usize) -> usize {
        (self.head + index) % N
    }

    fn evict_one(&mut self) {
        // Find the oldest *move* packet; if all are transitions, drop the oldest.
        let mut victim = 0;
        while victim < self.count && !is_move(self.slots[self.position(victim)]) {
            victim += 1;
        }
        if victim == self.count {
            victim = 0;
        }
        // Shift the packets before the victim one slot later, then advance head.
        // At N=256 this is a <= 5.6 KB in-memory copy and preserves all
        // pen-down / pen-up transitions (same semantics as PacketRingBuffer.kt).
        for i in (1..=victim).rev() {
            self.slots[self.position(i)] = self.slots[self.position(i - 1)];
        }
        self.head = (self.head + 1) % N;
        self.count -= 1;
    }

    fn push(&mut self, packet: PenPacket) {
        if self.count == N {
            self.evict_one();
        }
        self.slots[self.position(self.count)] = packet;
        self.count += 1;
    }

    /// Copies contiguous queued packets into `out`, returning the byte count.
    fn drain(&mut self, out: &mut [u8]) -> usize {
        let max_packets = (out.len() / PACKET_SIZE).min(self.count);
        for i in 0..max_packets {
            let packet = self.slots[self.position(i)];
            out[i * PACKET_SIZE..(i + 1) * PACKET_SIZE].copy_from_slice(&packet.to_bytes());
        }
        self.head = (self.head + max_packets) % N;
        self.count -= max_packets;
        max_packets * PACKET_SIZE
    }

    fn clear(&mut self) {
        self.slots = [PenPacket::default(); N];
        self.head = 0;
        self.count = 0;
    }
}

#[inline]
fn is_move(packet: PenPacket) -> bool {
    let action = packet.action & !BUTTON_FLAG;
    action == ACTION_MOVE || action == ACTION_HOVER_MOVE
}

pub struct PacketRing<const N: usize> {
    inner: Mutex<Inner<N>>,
    ready: Condvar,
}

impl<const N: usize> Default for PacketRing<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> PacketRing<N> {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner::new()),
            ready: Condvar::new(),
        }
    }

    /// Never blocks on I/O. Called from the UI thread once per `MotionEvent`
    /// (or once per 22-byte packet).
    pub fn write(&self, packet: PenPacket) {
        let mut inner = self.inner.lock().unwrap();
        let was_empty = inner.count == 0;
        inner.push(packet);
        if was_empty {
            self.ready.notify_one();
        }
    }

    /// Writes a raw 22-byte packet (convenience for C ABI / Kotlin adapters).
    pub fn write_bytes(&self, data: &[u8]) -> bool {
        if data.len() != PACKET_SIZE {
            return false;
        }
        let raw: &[u8; PACKET_SIZE] = data.try_into().unwrap();
        self.write(PenPacket::from_bytes(raw));
        true
    }

    /// Waits up to `timeout` for data, then drains everything queued into `out`.
    /// Returns the number of bytes copied into `out`, or 0 on timeout.
    pub fn wait_for_data_and_drain_count(&self, out: &mut [u8], timeout: Duration) -> usize {
        let mut inner = self.inner.lock().unwrap();
        if inner.count == 0 {
            let (guard, result) = self.ready.wait_timeout(inner, timeout).unwrap();
            inner = guard;
            if result.timed_out() && inner.count == 0 {
                return 0;
            }
        }
        inner.drain(out)
    }

    /// Waits up to `timeout` for data, then drains everything queued into `out`.
    /// Returns `false` if nothing arrived within the timeout (caller sends a
    /// heartbeat). I/O happens *after* the lock is released.
    pub fn wait_for_data_and_drain(&self, out: &mut [u8], timeout: Duration) -> bool {
        self.wait_for_data_and_drain_count(out, timeout) > 0
    }

    /// Non-blocking drain, for transports that poll their own sockets.
    pub fn drain(&self, out: &mut [u8]) -> usize {
        self.inner.lock().unwrap().drain(out)
    }

    pub fn is_empty(&self) -> bool {
        self.inner.lock().unwrap().count == 0
    }

    /// Call only when producer and consumer are stopped (connect/disconnect).
    pub fn clear(&self) {
        self.inner.lock().unwrap().clear();
    }

    pub fn capacity_bytes(&self) -> usize {
        N * PACKET_SIZE
    }
}

/// Convenience alias matching `PacketRingBuffer.DEFAULT_CAPACITY`.
pub type DefaultRing = PacketRing<DEFAULT_CAPACITY>;

#[cfg(test)]
mod tests {
    use super::*;

    fn move_packet(x: i32) -> PenPacket {
        PenPacket { tool_type: 2, action: ACTION_MOVE, x, ..PenPacket::default() }
    }

    fn down_packet(x: i32) -> PenPacket {
        PenPacket { tool_type: 2, action: 0, x, ..PenPacket::default() }
    }

    fn up_packet(x: i32) -> PenPacket {
        PenPacket { tool_type: 2, action: 4, x, ..PenPacket::default() }
    }

    #[test]
    fn keeps_order_and_evicts_oldest_move() {
        let ring = PacketRing::<4>::new();
        ring.write(down_packet(1));
        ring.write(move_packet(2));
        ring.write(move_packet(3));
        ring.write(move_packet(4));
        // Full: next write should evict oldest *move* (x=2), not the down.
        ring.write(up_packet(5));

        let mut out = [0u8; 4 * PACKET_SIZE];
        let bytes = ring.drain(&mut out);
        assert_eq!(bytes, 4 * PACKET_SIZE);
        let xs: Vec<i32> = (0..4)
            .map(|i| PenPacket::from_bytes(&out[i * PACKET_SIZE..(i + 1) * PACKET_SIZE].try_into().unwrap()).x)
            .collect();
        assert_eq!(xs, vec![1, 3, 4, 5]);
    }

    #[test]
    fn transitions_are_never_evicted_while_moves_exist() {
        let ring = PacketRing::<8>::new();
        for i in 0..8 {
            let p = match i {
                0 => down_packet(10),
                7 => up_packet(17),
                _ => move_packet(10 + i),
            };
            ring.write(p);
        }
        ring.write(move_packet(99)); // evicts move at x=11, keeps down/up
        let mut out = [0u8; 8 * PACKET_SIZE];
        let bytes = ring.drain(&mut out);
        assert_eq!(bytes, 8 * PACKET_SIZE);
        let actions: Vec<u8> = (0..8)
            .map(|i| PenPacket::from_bytes(&out[i * PACKET_SIZE..(i + 1) * PACKET_SIZE].try_into().unwrap()).action)
            .collect();
        assert_eq!(actions[0], 0);
        assert_eq!(actions[6], 4);
        assert_eq!(actions[7], 2);
    }

    #[test]
    fn wait_timeout_returns_false_when_idle() {
        let ring = DefaultRing::new();
        let mut out = [0u8; 256 * PACKET_SIZE];
        assert!(!ring.wait_for_data_and_drain(&mut out, Duration::from_millis(5)));
        ring.write(move_packet(42));
        assert_eq!(ring.wait_for_data_and_drain_count(&mut out, Duration::from_millis(100)), PACKET_SIZE);
        let p = PenPacket::from_bytes(&out[..PACKET_SIZE].try_into().unwrap());
        assert_eq!(p.x, 42);
    }

    #[test]
    fn clear_discards_everything() {
        let ring = PacketRing::<4>::new();
        ring.write(move_packet(1));
        ring.clear();
        assert!(ring.is_empty());
        let start = std::time::Instant::now();
        let mut out = [0u8; PACKET_SIZE];
        assert!(!ring.wait_for_data_and_drain(&mut out, Duration::from_millis(5)));
        assert!(start.elapsed() < Duration::from_millis(200));
    }
}
