//! End-to-end companion smoke test: feed a synthetic StylusBridge IPC stream
//! into a real App and verify the resulting freedraw element, pressure curve,
//! restored tool, and saved `.excalidraw` file.

use egui::vec2;
use egui_kittest::Harness;
use excalidraw_rs::app::{App, Tool};
use excalidraw_rs::model::Kind;
use excalidraw_rs::stylusbridge::StylusBridgeLink;
use std::io::Write;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::time::Duration;

fn pen_message(x: i32, y: i32, pressure: f32, tool: u8, touching: bool) -> Vec<u8> {
    let mut payload = [0u8; 32];
    payload[0..4].copy_from_slice(&x.to_le_bytes());
    payload[4..8].copy_from_slice(&y.to_le_bytes());
    payload[8..12].copy_from_slice(&pressure.to_bits().to_le_bytes());
    payload[12..16].copy_from_slice(&5i32.to_le_bytes());
    payload[16..20].copy_from_slice(&(-4i32).to_le_bytes());
    payload[20] = tool;
    payload[21] = u8::from(touching);
    payload[24..32].copy_from_slice(&1_000_000_000u64.to_le_bytes());
    let mut out = Vec::with_capacity(33);
    out.push(1);
    out.extend_from_slice(&payload);
    out
}

#[test]
fn ipc_pen_samples_produce_pressured_freedraw() {
    let dir = PathBuf::from("/tmp").join(format!(
        "sb-canvas-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("canvas.sock");
    let listener = UnixListener::bind(&socket).unwrap();

    let mut stream = Vec::new();
    stream.extend_from_slice(b"SBCS");
    stream.extend_from_slice(&1u16.to_le_bytes());
    stream.extend_from_slice(&[2u8, 1]); // ToolCommand: pen
    stream.extend_from_slice(&pen_message(10000, 10000, 0.25, 1, true));
    stream.extend_from_slice(&pen_message(20000, 15000, 0.5, 1, true));
    stream.extend_from_slice(&pen_message(30000, 20000, 0.75, 1, true));
    stream.extend_from_slice(&pen_message(30000, 20000, 0.0, 1, false));
    listener.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_secs(5) {
            match listener.accept() {
                Ok((mut s, _)) => {
                    s.write_all(&stream).unwrap();
                    std::thread::sleep(Duration::from_millis(300));
                    return;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => return,
            }
        }
    });

    let path_for_app = socket.clone();
    let mut h = Harness::builder()
        .with_size(vec2(1440.0, 800.0))
        .with_max_steps(30)
        .with_step_dt(1.0 / 60.0)
        .wgpu()
        .build_eframe(move |cc| {
            let mut app = App::new(&cc.egui_ctx, None, None);
            app.file_dialogs = false;
            app.own_title_bar = true;
            app.new_tab();
            app.ed.style.pressure = true;
            app.stylusbridge = Some(StylusBridgeLink::new(path_for_app));
            app
        });

    h.run_steps(3);
    let ctx = h.ctx.clone();
    for i in 0..200 {
        // Harness skips eframe's raw_input_hook; run it as the native loop does.
        let mut raw = std::mem::take(h.input_mut());
        eframe::App::raw_input_hook(h.state_mut(), &ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
        let done = h
            .state()
            .stylusbridge
            .as_ref()
            .is_some_and(|link| link.samples_received >= 4 && !link.touching());
        if done && !h.state().ed.elements().is_empty() && h.state().tool == Tool::Select {
            break;
        }
        if i == 199 {
            panic!(
                "timed out waiting for IPC stroke: samples={:?} tool={:?} els={}",
                h.state().stylusbridge.as_ref().map(|l| l.samples_received),
                h.state().tool,
                h.state().ed.elements().len()
            );
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    h.run_steps(3);
    server.join().unwrap();

    let els = h.state().ed.elements();
    assert_eq!(els.len(), 1, "expected one freedraw stroke");
    assert_eq!(els[0].kind, Kind::Freedraw);
    assert_eq!(els[0].simulate_pressure, Some(false));
    assert_eq!(els[0].pressures.len(), 3);
    for (got, want) in els[0].pressures.iter().zip([0.25, 0.5, 0.75]) {
        assert!((got - want).abs() < 1e-4, "pressure {got} != {want}");
    }
    assert_eq!(h.state().tool, Tool::Select, "previous tool restored after lift");

    let out = dir.join("out.excalidraw");
    let ctx = h.ctx.clone();
    assert!(h.state_mut().save_path(&ctx, &out));
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    let saved_el = &saved["elements"][0];
    assert_eq!(saved_el["type"], "freedraw");
    assert_eq!(saved_el["simulatePressure"], false);
    let pressures = saved_el["pressures"].as_array().unwrap();
    assert_eq!(pressures.len(), 3);
    for (got, want) in pressures.iter().zip([0.25, 0.5, 0.75]) {
        assert!((got.as_f64().unwrap() - want).abs() < 1e-4);
    }

    std::fs::remove_dir_all(dir).unwrap();
}
