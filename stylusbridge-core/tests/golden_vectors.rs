use std::fs;
use std::path::PathBuf;

use stylusbridge_core::android::tilt_degrees;
use stylusbridge_core::crypto::{
    is_discovery_question, make_discovery_answer, pc_proof, tablet_proof, NONCE_SIZE,
};
use stylusbridge_core::pressure::{PressureCurve, PressureLut};
use stylusbridge_core::wire::{
    Decoded, PacketDecoder, PenPacket, PACKET_SIZE,
};

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name);
    fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", name))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    assert!(text.len() % 2 == 0, "odd hex length: {text}");
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn wire_golden() {
    for line in fixture("wire.txt").lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        match parts[0] {
            "packet" => {
                assert_eq!(parts.len(), 9, "{line}");
                let packet = PenPacket {
                    tool_type: parts[1].parse().unwrap(),
                    action: parts[2].parse().unwrap(),
                    x: parts[3].parse().unwrap(),
                    y: parts[4].parse().unwrap(),
                    pressure: parts[5].parse().unwrap(),
                    tilt_x: parts[6].parse().unwrap(),
                    tilt_y: parts[7].parse().unwrap(),
                };
                let raw = packet.to_bytes();
                assert_eq!(hex(&raw), parts[8], "{line}");
                assert_eq!(PenPacket::from_bytes(&raw), packet);
                let mut decoder = PacketDecoder::new();
                let mut out = Vec::new();
                decoder.feed(&raw, |d| out.push(d));
                assert_eq!(out.len(), 1);
                match out[0] {
                    Decoded::Event(event) => {
                        assert_eq!(event.tool_type, packet.tool_type);
                        assert_eq!(event.action, packet.action);
                        assert_eq!(event.x, packet.x);
                        assert_eq!(event.y, packet.y);
                        assert_eq!(event.pressure, packet.pressure as f32 / 4096.0);
                        assert_eq!(event.tilt_x, packet.tilt_x);
                        assert_eq!(event.tilt_y, packet.tilt_y);
                    }
                    other => panic!("expected event, got {other:?}"),
                }
            }
            "heartbeat" => {
                assert_eq!(parts.len(), 2, "{line}");
                assert_eq!(hex(&PenPacket::HEARTBEAT), parts[1]);
                let raw: [u8; PACKET_SIZE] = unhex(parts[1]).try_into().unwrap();
                assert!(PenPacket::is_heartbeat(&raw));
                let mut decoder = PacketDecoder::new();
                let mut out = Vec::new();
                decoder.feed(&raw, |d| out.push(d));
                assert_eq!(out, vec![Decoded::Heartbeat]);
            }
            "tablet" => {
                assert_eq!(parts.len(), 4, "{line}");
                let width: i32 = parts[1].parse().unwrap();
                let height: i32 = parts[2].parse().unwrap();
                let packet = PenPacket::tablet_size(width, height);
                let raw = packet.to_bytes();
                assert_eq!(hex(&raw), parts[3], "{line}");
                let mut decoder = PacketDecoder::new();
                let mut out = Vec::new();
                decoder.feed(&raw, |d| out.push(d));
                assert_eq!(out, vec![Decoded::TabletSize { width, height }]);
            }
            other => panic!("unknown wire fixture line: {other}"),
        }
    }
}

#[test]
fn pressure_golden() {
    let text = fixture("pressure.txt");
    let mut curves = Vec::new();
    let mut luts: Vec<(String, Vec<i32>)> = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("curve ") {
            let (name, serialized) = rest.split_once(' ').unwrap();
            curves.push((name.to_string(), serialized.to_string()));
        } else if let Some(rest) = line.strip_prefix("lut ") {
            let name = rest.trim().to_string();
            let values: Vec<i32> = lines
                .next()
                .unwrap()
                .split_whitespace()
                .map(|v| v.parse().unwrap())
                .collect();
            assert_eq!(values.len(), 4097, "lut {name}");
            luts.push((name, values));
        } else {
            panic!("unknown pressure fixture line: {line}");
        }
    }

    assert_eq!(curves.len(), 4);
    assert_eq!(luts.len(), 4);
    for (name, serialized) in &curves {
        let parsed = PressureCurve::from_string(serialized);
        let expected_curve = match name.as_str() {
            "linear" => PressureCurve::linear(),
            "soft" => PressureCurve::soft(),
            "firm" => PressureCurve::firm(),
            "sliders_30_12" => PressureCurve::from_sliders(30, 12),
            other => panic!("unknown curve {other}"),
        };
        assert_eq!(&parsed, &expected_curve, "curve {name} from serialized string");
        assert_eq!(
            PressureCurve::from_string(&parsed.to_string()),
            parsed,
            "curve {name} rust roundtrip"
        );

        let lut = PressureLut::from_curve(&parsed);
        let expected_lut = &luts.iter().find(|(n, _)| n == name).unwrap().1;
        for (i, expected) in expected_lut.iter().enumerate() {
            assert_eq!(
                lut.evaluate(i as i32),
                *expected,
                "curve {name} pressure {i}"
            );
        }
    }
}

#[test]
fn tilt_golden() {
    for line in fixture("tilt.txt").lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(parts.len(), 4, "{line}");
        let tilt = f32::from_bits(u32::from_str_radix(parts[0], 16).unwrap());
        let orientation = f32::from_bits(u32::from_str_radix(parts[1], 16).unwrap());
        let expected_x: i32 = parts[2].parse().unwrap();
        let expected_y: i32 = parts[3].parse().unwrap();
        assert_eq!(
            tilt_degrees(tilt, orientation),
            (expected_x, expected_y),
            "tilt {tilt} orientation {orientation}"
        );
    }
}

#[test]
fn crypto_golden() {
    let text = fixture("crypto.txt");
    let mut fields = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line.split_once(' ').unwrap();
        fields.push((key.to_string(), value.to_string()));
    }
    let get = |key: &str| -> &str {
        fields
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .unwrap_or_else(|| panic!("missing fixture key {key}"))
    };

    let password = get("password");
    let tablet_nonce = unhex(get("tablet_nonce"));
    let pc_nonce = unhex(get("pc_nonce"));
    assert_eq!(tablet_nonce.len(), NONCE_SIZE);
    assert_eq!(pc_nonce.len(), NONCE_SIZE);
    assert_eq!(hex(&pc_proof(password, &tablet_nonce, &pc_nonce)), get("pc_proof"));
    assert_eq!(
        hex(&tablet_proof(password, &tablet_nonce, &pc_nonce)),
        get("tablet_proof")
    );

    let mut probe = unhex(get("discovery_question"));
    assert!(is_discovery_question(&probe));
    assert!(make_discovery_answer(&mut probe));
    assert_eq!(hex(&probe), get("discovery_answer"));
}
