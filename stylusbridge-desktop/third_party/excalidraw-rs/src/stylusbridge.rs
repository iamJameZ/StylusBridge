//! StylusBridge companion link: a non-blocking Unix-socket IPC client that
//! injects pressure-aware pen samples into egui and filters OS pointer input
//! over the canvas while the link is active.

use crate::app::Tool;
use egui::{Event, Modifiers, PointerButton, Pos2, TouchDeviceId, TouchId, TouchPhase};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const TYPE_PEN_SAMPLE: u8 = 1;
pub const TYPE_TOOL_COMMAND: u8 = 2;
pub const TYPE_STATUS: u8 = 3;
pub const TYPE_HOVER_CONFIG: u8 = 4;
pub const HELLO_VERSION: u16 = 1;
pub const TOOL_RESTORE: u8 = 0;
pub const TOOL_PEN: u8 = 1;
pub const TOOL_ERASER: u8 = 2;
pub const STATUS_READY: u8 = 1;
pub const STATUS_ACTIVE: u8 = 2;

pub const PEN_SAMPLE_SIZE: usize = 32;
pub const PEN_MESSAGE_SIZE: usize = 1 + PEN_SAMPLE_SIZE;
pub const HELLO_SIZE: usize = 6;

const RECONNECT_DELAY: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WirePenSample {
    pub x: i32,
    pub y: i32,
    pub pressure: f32,
    pub tilt_x: i32,
    pub tilt_y: i32,
    pub tool: u8,
    pub touching: bool,
    pub button_pressed: bool,
    pub hovering: bool,
    pub timestamp_ns: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WireMessage {
    PenSample(WirePenSample),
    ToolCommand(u8),
    HoverConfig { style: u8, always: bool },
}

pub fn parse_pen_sample_payload(payload: &[u8; PEN_SAMPLE_SIZE]) -> WirePenSample {
    let i32_at = |at: usize| i32::from_le_bytes(payload[at..at + 4].try_into().unwrap());
    let pressure_bits = u32::from_le_bytes(payload[8..12].try_into().unwrap());
    let timestamp_ns = u64::from_le_bytes(payload[24..32].try_into().unwrap());
    WirePenSample {
        x: i32_at(0),
        y: i32_at(4),
        pressure: f32::from_bits(pressure_bits),
        tilt_x: i32_at(12),
        tilt_y: i32_at(16),
        tool: payload[20],
        touching: payload[21] != 0,
        button_pressed: payload[22] != 0,
        hovering: payload[23] != 0,
        timestamp_ns,
    }
}

struct LinkShared {
    rx: Mutex<Vec<u8>>,
    closed: AtomicBool,
}

pub struct StylusBridgeLink {
    path: PathBuf,
    writer: Option<UnixStream>,
    shared: Option<Arc<LinkShared>>,
    reader: Option<std::thread::JoinHandle<()>>,
    rx: Vec<u8>,
    hello_received: bool,
    next_connect: Instant,
    active_status_sent: bool,
    saved_tool: Option<Tool>,
    restore_pending: bool,
    touching: bool,
    active_tool: u8,
    last_pos: Option<Pos2>,
    last_os_in_canvas: bool,
    hover_indicator: Option<(Pos2, u8)>,
    hover_style: u8,
    hover_always: bool,
    pub samples_received: u64,
    pub tool_commands_received: u64,
    pub protocol_errors: u64,
}

impl StylusBridgeLink {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            writer: None,
            shared: None,
            reader: None,
            rx: Vec::new(),
            hello_received: false,
            next_connect: Instant::now(),
            active_status_sent: false,
            saved_tool: None,
            restore_pending: false,
            touching: false,
            active_tool: 0,
            last_pos: None,
            last_os_in_canvas: false,
            hover_indicator: None,
            hover_style: 0,
            hover_always: false,
            samples_received: 0,
            tool_commands_received: 0,
            protocol_errors: 0,
        }
    }

    pub fn active(&self) -> bool {
        self.writer.is_some() && self.hello_received
    }

    pub fn touching(&self) -> bool {
        self.touching
    }

    /// Screen-space hover indicator position and tool (1 pen, 2 eraser).
    pub fn hover_indicator(&self) -> Option<(Pos2, u8)> {
        self.hover_indicator
    }

    /// (style, always_show): style 0 ring+dot, 1 ring, 2 dot, 3 crosshair.
    pub fn hover_config(&self) -> (u8, bool) {
        (self.hover_style, self.hover_always)
    }

    fn apply_hover_config(&mut self, style: u8, always: bool) {
        self.hover_style = style.min(3);
        self.hover_always = always;
        if self.touching {
            if always {
                self.hover_indicator = self
                    .last_pos
                    .map(|pos| (pos, self.active_tool.max(1)));
            } else {
                self.hover_indicator = None;
            }
        }
    }

    fn disconnect(&mut self) {
        if let Some(writer) = self.writer.take() {
            let _ = writer.shutdown(std::net::Shutdown::Both);
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        self.shared = None;
        self.hello_received = false;
        self.active_status_sent = false;
        self.rx.clear();
        self.next_connect = Instant::now() + RECONNECT_DELAY;
    }

    fn connect_if_needed(&mut self, ctx: &egui::Context) {
        if self.writer.is_some() || Instant::now() < self.next_connect {
            return;
        }
        match UnixStream::connect(&self.path) {
            Ok(stream) => {
                let Ok(read_stream) = stream.try_clone() else {
                    self.next_connect = Instant::now() + RECONNECT_DELAY;
                    return;
                };
                let shared = Arc::new(LinkShared {
                    rx: Mutex::new(Vec::new()),
                    closed: AtomicBool::new(false),
                });
                let reader_shared = shared.clone();
                let reader_ctx = ctx.clone();
                let reader = std::thread::spawn(move || {
                    let mut read_stream = read_stream;
                    let mut buf = [0u8; 4096];
                    loop {
                        match read_stream.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => {
                                if let Ok(mut rx) = reader_shared.rx.lock() {
                                    rx.extend_from_slice(&buf[..n]);
                                }
                                reader_ctx.request_repaint();
                            }
                            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                            Err(_) => break,
                        }
                    }
                    reader_shared.closed.store(true, Ordering::Release);
                    reader_ctx.request_repaint();
                });
                self.writer = Some(stream);
                self.shared = Some(shared);
                self.reader = Some(reader);
                self.rx.clear();
                self.hello_received = false;
                self.active_status_sent = false;
                self.send_status(STATUS_READY);
            }
            Err(_) => {
                self.next_connect = Instant::now() + RECONNECT_DELAY;
            }
        }
    }

    fn send_status(&mut self, code: u8) {
        if let Some(writer) = self.writer.as_mut() {
            let _ = writer.write_all(&[TYPE_STATUS, code]);
        }
    }

    fn protocol_error(&mut self) {
        self.protocol_errors += 1;
        self.disconnect();
    }

    pub fn poll(&mut self, ctx: &egui::Context) -> Vec<WireMessage> {
        self.connect_if_needed(ctx);
        let mut out = Vec::new();
        let mut closed = false;
        if let Some(shared) = &self.shared {
            closed = shared.closed.load(Ordering::Acquire);
            if let Ok(mut incoming) = shared.rx.lock() {
                if !incoming.is_empty() {
                    self.rx.extend_from_slice(&incoming);
                    incoming.clear();
                }
            }
        }
        self.parse_available(&mut out);
        if !out.is_empty() && !self.active_status_sent && self.active() {
            self.active_status_sent = true;
            self.send_status(STATUS_ACTIVE);
        }
        if closed {
            self.disconnect();
        }
        out
    }

    fn parse_available(&mut self, out: &mut Vec<WireMessage>) {
        loop {
            if !self.hello_received {
                if self.rx.len() < HELLO_SIZE {
                    break;
                }
                if &self.rx[..4] != b"SBCS" {
                    self.protocol_error();
                    break;
                }
                let version = u16::from_le_bytes([self.rx[4], self.rx[5]]);
                if version != HELLO_VERSION {
                    self.protocol_error();
                    break;
                }
                self.rx.drain(..HELLO_SIZE);
                self.hello_received = true;
                continue;
            }
            if self.rx.is_empty() {
                break;
            }
            match self.rx[0] {
                TYPE_PEN_SAMPLE => {
                    if self.rx.len() < PEN_MESSAGE_SIZE {
                        break;
                    }
                    let mut payload = [0u8; PEN_SAMPLE_SIZE];
                    payload.copy_from_slice(&self.rx[1..PEN_MESSAGE_SIZE]);
                    let sample = parse_pen_sample_payload(&payload);
                    self.rx.drain(..PEN_MESSAGE_SIZE);
                    self.samples_received += 1;
                    out.push(WireMessage::PenSample(sample));
                }
                TYPE_TOOL_COMMAND => {
                    if self.rx.len() < 2 {
                        break;
                    }
                    let tool = self.rx[1];
                    self.rx.drain(..2);
                    if tool <= TOOL_ERASER {
                        self.tool_commands_received += 1;
                        out.push(WireMessage::ToolCommand(tool));
                    }
                }
                TYPE_HOVER_CONFIG => {
                    if self.rx.len() < 3 {
                        break;
                    }
                    let style = self.rx[1];
                    let always = self.rx[2] != 0;
                    self.rx.drain(..3);
                    out.push(WireMessage::HoverConfig { style, always });
                }
                _ => {
                    self.protocol_error();
                    break;
                }
            }
        }
    }

    fn override_tool(&mut self, tool: &mut Tool, wanted: u8) {
        let target = if wanted == TOOL_ERASER { Tool::Eraser } else { Tool::Draw };
        if self.saved_tool.is_none() {
            self.saved_tool = Some(*tool);
        }
        self.restore_pending = false;
        if *tool != target {
            *tool = target;
        }
    }

    /// The restored tool must not take effect until after the frame that
    /// processes the lift event; otherwise a short tap's press event would use
    /// the restored tool instead of the pen/eraser.
    fn schedule_tool_restore(&mut self) {
        if self.saved_tool.is_some() {
            self.restore_pending = true;
        }
    }

    fn flush_pending_tool_restore(&mut self, tool: &mut Tool) {
        if !self.restore_pending || self.touching {
            return;
        }
        self.restore_pending = false;
        if let Some(previous) = self.saved_tool.take() {
            *tool = previous;
        }
    }

    fn filter_os_events(
        &mut self,
        canvas_rect: Option<egui::Rect>,
        ctx: &egui::Context,
        input: &mut egui::RawInput,
    ) {
        let Some(canvas_rect) = canvas_rect else {
            self.last_os_in_canvas = false;
            return;
        };
        let mut last_in = self.last_os_in_canvas;
        input.events.retain(|event| match event {
            Event::PointerMoved(pos) => {
                last_in = pos_on_canvas(canvas_rect, *pos, ctx);
                !last_in
            }
            Event::PointerButton { pos, .. } => {
                last_in = pos_on_canvas(canvas_rect, *pos, ctx);
                !last_in
            }
            Event::Touch { pos, .. } => !pos_on_canvas(canvas_rect, *pos, ctx),
            Event::PointerGone => {
                let drop = last_in;
                last_in = false;
                !drop
            }
            _ => true,
        });
        self.last_os_in_canvas = last_in;
    }

    fn emit_lift(&mut self, tool: &mut Tool, events: &mut Vec<Event>, pos: Pos2) {
        events.push(Event::Touch {
            device_id: TouchDeviceId(0x5354),
            id: TouchId(1),
            phase: TouchPhase::End,
            pos,
            force: None,
        });
        events.push(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        });
        self.touching = false;
        self.active_tool = 0;
        self.hover_indicator = None;
        self.schedule_tool_restore();
        let _ = tool;
    }

    fn handle_sample(
        &mut self,
        sample: WirePenSample,
        pos: Pos2,
        tool: &mut Tool,
        events: &mut Vec<Event>,
    ) {
        if sample.touching {
            self.hover_indicator = self.hover_always.then_some((pos, sample.tool));
            let force = Some(sample.pressure.clamp(0.0, 1.0).max(0.001));
            if !self.touching {
                self.override_tool(tool, sample.tool);
                events.push(Event::Touch {
                    device_id: TouchDeviceId(0x5354),
                    id: TouchId(1),
                    phase: TouchPhase::Start,
                    pos,
                    force,
                });
                events.push(Event::PointerMoved(pos));
                events.push(Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                });
                self.touching = true;
                self.active_tool = sample.tool;
            } else if sample.tool != self.active_tool {
                let old = self.last_pos.unwrap_or(pos);
                events.push(Event::Touch {
                    device_id: TouchDeviceId(0x5354),
                    id: TouchId(1),
                    phase: TouchPhase::End,
                    pos: old,
                    force: None,
                });
                events.push(Event::PointerButton {
                    pos: old,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                });
                self.override_tool(tool, sample.tool);
                events.push(Event::Touch {
                    device_id: TouchDeviceId(0x5354),
                    id: TouchId(1),
                    phase: TouchPhase::Start,
                    pos,
                    force,
                });
                events.push(Event::PointerMoved(pos));
                events.push(Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                });
                self.active_tool = sample.tool;
            } else {
                events.push(Event::Touch {
                    device_id: TouchDeviceId(0x5354),
                    id: TouchId(1),
                    phase: TouchPhase::Move,
                    pos,
                    force,
                });
                events.push(Event::PointerMoved(pos));
            }
            self.last_pos = Some(pos);
        } else {
            if self.touching {
                let end_pos = self.last_pos.unwrap_or(pos);
                self.emit_lift(tool, events, end_pos);
            }
            self.hover_indicator = sample.hovering.then_some((pos, sample.tool));
            events.push(Event::PointerMoved(pos));
            self.last_pos = Some(pos);
        }
    }

    /// Polls the socket, filters OS pointer events over the canvas when the
    /// link is active, and appends pressure-aware synthetic input events.
    pub fn handle_input(
        &mut self,
        canvas_rect: Option<egui::Rect>,
        ctx: &egui::Context,
        tool: &mut Tool,
        input: &mut egui::RawInput,
    ) {
        self.flush_pending_tool_restore(tool);
        let was_active = self.active();
        let messages = self.poll(ctx);
        let active = self.active();
        if active {
            self.filter_os_events(canvas_rect, ctx, input);
        }
        let mut events = Vec::new();
        if was_active && !active {
            self.hover_indicator = None;
            if self.touching {
                let end = self.last_pos.unwrap_or(Pos2::ZERO);
                self.emit_lift(tool, &mut events, end);
            }
        }
        for message in messages {
            match message {
                WireMessage::ToolCommand(code) => match code {
                    TOOL_RESTORE => self.schedule_tool_restore(),
                    TOOL_PEN => self.override_tool(tool, TOOL_PEN),
                    TOOL_ERASER => self.override_tool(tool, TOOL_ERASER),
                    _ => {}
                },
                WireMessage::HoverConfig { style, always } => {
                    self.apply_hover_config(style, always);
                }
                WireMessage::PenSample(sample) => {
                    let pos = canvas_rect.and_then(|rect| {
                        let pos = map_pos(rect, sample.x, sample.y);
                        pos_on_canvas(rect, pos, ctx).then_some(pos)
                    });
                    if let Some(pos) = pos {
                        self.handle_sample(sample, pos, tool, &mut events);
                    } else {
                        self.hover_indicator = None;
                        if self.touching {
                            let end = self.last_pos.unwrap_or(Pos2::ZERO);
                            self.emit_lift(tool, &mut events, end);
                        }
                    }
                }
            }
        }
        if !events.is_empty() {
            input.events.extend(events);
        }
    }
}

impl Drop for StylusBridgeLink {
    fn drop(&mut self) {
        self.disconnect();
    }
}

fn pos_on_canvas(canvas_rect: egui::Rect, pos: Pos2, ctx: &egui::Context) -> bool {
    canvas_rect.contains(pos)
        && ctx
            .layer_id_at(pos)
            .is_none_or(|layer| layer == egui::LayerId::background())
}

fn map_pos(canvas_rect: egui::Rect, x: i32, y: i32) -> Pos2 {
    let nx = (x as f32 / 65535.0).clamp(0.0, 1.0);
    let ny = (y as f32 / 65535.0).clamp(0.0, 1.0);
    Pos2::new(
        canvas_rect.left() + nx * canvas_rect.width(),
        canvas_rect.top() + ny * canvas_rect.height(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::net::UnixListener;

    fn pen_payload(x: i32, y: i32, pressure: f32, tool: u8, touching: bool) -> [u8; PEN_SAMPLE_SIZE] {
        let mut out = [0u8; PEN_SAMPLE_SIZE];
        out[0..4].copy_from_slice(&x.to_le_bytes());
        out[4..8].copy_from_slice(&y.to_le_bytes());
        out[8..12].copy_from_slice(&pressure.to_bits().to_le_bytes());
        out[12..16].copy_from_slice(&7i32.to_le_bytes());
        out[16..20].copy_from_slice(&(-9i32).to_le_bytes());
        out[20] = tool;
        out[21] = u8::from(touching);
        out[22] = 0;
        out[24..32].copy_from_slice(&123u64.to_le_bytes());
        out
    }

    fn pen_message(sample: &[u8; PEN_SAMPLE_SIZE]) -> Vec<u8> {
        let mut out = Vec::with_capacity(PEN_MESSAGE_SIZE);
        out.push(TYPE_PEN_SAMPLE);
        out.extend_from_slice(sample);
        out
    }

    #[test]
    fn parses_pen_payload_fields() {
        let mut payload = pen_payload(1234, -5, 0.75, 2, true);
        payload[23] = 1;
        let sample = parse_pen_sample_payload(&payload);
        assert_eq!(sample.x, 1234);
        assert_eq!(sample.y, -5);
        assert_eq!(sample.pressure, 0.75);
        assert_eq!(sample.tilt_x, 7);
        assert_eq!(sample.tilt_y, -9);
        assert_eq!(sample.tool, 2);
        assert!(sample.touching);
        assert!(!sample.button_pressed);
        assert!(sample.hovering);
        assert_eq!(sample.timestamp_ns, 123);
    }

    #[test]
    fn hover_indicator_follows_hover_and_clears_on_touch() {
        let canvas = egui::Rect::from_min_size(Pos2::new(100.0, 50.0), egui::vec2(800.0, 600.0));
        let mut link = StylusBridgeLink {
            path: PathBuf::new(),
            writer: None,
            shared: None,
            reader: None,
            rx: Vec::new(),
            hello_received: true,
            next_connect: Instant::now() + Duration::from_secs(60),
            active_status_sent: true,
            saved_tool: None,
            restore_pending: false,
            touching: false,
            active_tool: 0,
            last_pos: None,
            last_os_in_canvas: false,
            hover_indicator: None,
            hover_style: 0,
            hover_always: false,
            samples_received: 0,
            tool_commands_received: 0,
            protocol_errors: 0,
        };
        let mut tool = Tool::Select;
        let mut events = Vec::new();
        let pos = map_pos(canvas, 32768, 16384);

        let mut hover_payload = pen_payload(32768, 16384, 0.0, TOOL_PEN, false);
        hover_payload[23] = 1;
        let hover = parse_pen_sample_payload(&hover_payload);
        link.handle_sample(hover, pos, &mut tool, &mut events);
        assert_eq!(link.hover_indicator(), Some((pos, TOOL_PEN)));

        let down = parse_pen_sample_payload(&pen_payload(32768, 16384, 0.5, TOOL_PEN, true));
        link.handle_sample(down, pos, &mut tool, &mut events);
        assert_eq!(link.hover_indicator(), None);

        let up = parse_pen_sample_payload(&pen_payload(32768, 16384, 0.0, TOOL_PEN, false));
        link.handle_sample(up, pos, &mut tool, &mut events);
        assert_eq!(link.hover_indicator(), None);

        // Always-show keeps the indicator at the active position while writing.
        link.apply_hover_config(2, true);
        assert_eq!(link.hover_config(), (2, true));
        link.handle_sample(down, pos, &mut tool, &mut events);
        assert_eq!(link.hover_indicator(), Some((pos, TOOL_PEN)));
        link.apply_hover_config(2, false);
        assert_eq!(link.hover_indicator(), None);
    }

    #[test]
    fn injects_pressure_and_restores_tool() {
        let canvas = egui::Rect::from_min_size(Pos2::new(100.0, 50.0), egui::vec2(800.0, 600.0));
        let mut tool = Tool::Select;
        let mut link = StylusBridgeLink {
            path: PathBuf::new(),
            writer: None,
            shared: None,
            reader: None,
            rx: Vec::new(),
            hello_received: true,
            next_connect: Instant::now() + Duration::from_secs(60),
            active_status_sent: true,
            saved_tool: None,
            restore_pending: false,
            touching: false,
            active_tool: 0,
            last_pos: None,
            last_os_in_canvas: false,
            hover_indicator: None,
            hover_style: 0,
            hover_always: false,
            samples_received: 0,
            tool_commands_received: 0,
            protocol_errors: 0,
        };
        let mut events = Vec::new();
        let pos = map_pos(canvas, 32768, 16384);
        let first = parse_pen_sample_payload(&pen_payload(32768, 16384, 0.6, TOOL_PEN, true));
        link.handle_sample(first, pos, &mut tool, &mut events);
        assert_eq!(tool, Tool::Draw);
        assert!(link.touching());
        assert!(events.iter().any(|e| matches!(e, Event::Touch { phase: TouchPhase::Start, force: Some(f), .. } if (*f - 0.6).abs() < 1e-6)));
        assert!(events.iter().any(|e| matches!(e, Event::PointerButton { pressed: true, .. })));
        assert!((pos.x - 500.0).abs() < 1.0);
        assert!((pos.y - 200.0).abs() < 1.0);

        events.clear();
        let eraser = parse_pen_sample_payload(&pen_payload(32768, 16384, 0.6, TOOL_ERASER, true));
        link.handle_sample(eraser, pos, &mut tool, &mut events);
        assert_eq!(tool, Tool::Eraser);
        assert!(events.iter().any(|e| matches!(e, Event::PointerButton { pressed: false, .. })));
        assert!(events.iter().any(|e| matches!(e, Event::PointerButton { pressed: true, .. })));

        events.clear();
        let up = parse_pen_sample_payload(&pen_payload(32768, 16384, 0.0, TOOL_ERASER, false));
        link.handle_sample(up, pos, &mut tool, &mut events);
        assert_eq!(tool, Tool::Eraser, "tool stays active for the lift frame");
        assert!(!link.touching());
        assert!(events.iter().any(|e| matches!(e, Event::Touch { phase: TouchPhase::End, force: None, .. })));
        link.flush_pending_tool_restore(&mut tool);
        assert_eq!(tool, Tool::Select, "previous tool restored on the next frame");
    }

    #[test]
    fn filters_os_pointer_over_canvas() {
        let canvas = egui::Rect::from_min_size(Pos2::new(100.0, 50.0), egui::vec2(800.0, 600.0));
        let mut link = StylusBridgeLink::new(PathBuf::new());
        let mut input = egui::RawInput {
            events: vec![
                Event::PointerMoved(Pos2::new(500.0, 300.0)),
                Event::PointerButton {
                    pos: Pos2::new(500.0, 300.0),
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
                Event::PointerMoved(Pos2::new(20.0, 20.0)),
                Event::PointerGone,
            ],
            ..Default::default()
        };
        let ctx = egui::Context::default();
        link.filter_os_events(Some(canvas), &ctx, &mut input);
        assert_eq!(input.events, vec![Event::PointerMoved(Pos2::new(20.0, 20.0)), Event::PointerGone]);

        // A PointerGone after the OS pointer left the canvas is passed through.
        let mut input = egui::RawInput {
            events: vec![Event::PointerGone],
            ..Default::default()
        };
        link.filter_os_events(Some(canvas), &ctx, &mut input);
        assert_eq!(input.events, vec![Event::PointerGone]);

        // No canvas filter when a non-drawing page (home/dialog) is shown.
        let mut input = egui::RawInput {
            events: vec![Event::PointerMoved(Pos2::new(500.0, 300.0))],
            ..Default::default()
        };
        link.filter_os_events(None, &ctx, &mut input);
        assert_eq!(input.events, vec![Event::PointerMoved(Pos2::new(500.0, 300.0))]);
    }

    #[test]
    fn maps_normalized_samples_across_canvas_rect() {
        let canvas = egui::Rect::from_min_size(Pos2::new(100.0, 50.0), egui::vec2(800.0, 600.0));
        let p0 = map_pos(canvas, 0, 0);
        let p1 = map_pos(canvas, 65535, 65535);
        let mid = map_pos(canvas, 32768, 16384);
        assert_eq!(p0, Pos2::new(100.0, 50.0));
        assert!((p1.x - 900.0).abs() < 0.01);
        assert!((p1.y - 650.0).abs() < 0.01);
        assert!((mid.x - 500.0).abs() < 1.0);
        assert!((mid.y - 200.0).abs() < 1.0);
    }

    #[test]
    fn receives_messages_over_socket() {
        let dir = std::env::temp_dir().join(format!("stylusbridge-link-{}", crate::model::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("canvas.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let mut stream = Vec::new();
        stream.extend_from_slice(b"SBCS");
        stream.extend_from_slice(&HELLO_VERSION.to_le_bytes());
        stream.extend_from_slice(&[TYPE_HOVER_CONFIG, 3, 1]);
        stream.extend_from_slice(&[TYPE_TOOL_COMMAND, TOOL_PEN]);
        stream.extend_from_slice(&pen_message(&pen_payload(1234, 5678, 0.5, TOOL_PEN, true)));
        stream.extend_from_slice(&pen_message(&pen_payload(1234, 5678, 0.0, TOOL_PEN, false)));
        let sender = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            s.write_all(&stream).unwrap();
            std::thread::sleep(Duration::from_millis(50));
        });
        let ctx = egui::Context::default();
        let mut link = StylusBridgeLink::new(&path);
        let mut messages = Vec::new();
        for _ in 0..100 {
            messages = link.poll(&ctx);
            if messages.len() >= 4 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        sender.join().unwrap();
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[0], WireMessage::HoverConfig { style: 3, always: true });
        assert_eq!(messages[1], WireMessage::ToolCommand(TOOL_PEN));
        match messages[2] {
            WireMessage::PenSample(s) => {
                assert_eq!(s.x, 1234);
                assert!(s.touching);
            }
            _ => panic!("expected pen sample"),
        }
        assert!(link.active());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
