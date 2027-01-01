//! Compares the ported drawing algorithms with output of the original TypeScript.

use excalidraw_rs::freehand;
use excalidraw_rs::geom::Pt;
use excalidraw_rs::rough::{self, Fill, Op, Options, Seg, SetKind};
use serde_json::Value;

fn reference() -> Value {
    serde_json::from_str(include_str!("data/reference.json")).unwrap()
}

fn numbers(ops: &[Op]) -> Vec<(&'static str, Vec<f64>)> {
    ops.iter()
        .map(|op| match op {
            Op::Move(p) => ("move", p.to_vec()),
            Op::Line(p) => ("lineTo", p.to_vec()),
            Op::Curve(a, b, c) => ("bcurveTo", [*a, *b, *c].concat()),
        })
        .collect()
}

#[test]
fn shapes_match_the_original() {
    let mut failures = vec![];
    let data = reference();
    for shape in data["shapes"].as_array().unwrap() {
        let name = shape["name"].as_str().unwrap();
        let parts: Vec<_> = name.split('/').collect();
        let mut o = Options::new(parts[3].parse().unwrap());
        o.roughness = parts[2].parse().unwrap();
        o.stroke_width = 2.0;
        o.fill_weight = 1.0;
        o.hachure_gap = 8.0;
        o.fill = Some(Fill::parse(parts[1]));
        o.preserve_vertices = o.roughness < 2.0;
        let got = match parts[0] {
            "rectangle" => rough::rectangle(200.0, 120.0, &o),
            "ellipse" => {
                o.curve_fitting = 1.0;
                rough::ellipse(100.0, 60.0, 200.0, 120.0, &o)
            }
            "polygon" => {
                rough::polygon(&[[101.0, 0.0], [200.0, 61.0], [101.0, 120.0], [0.0, 61.0]], &o)
            }
            "curve" => rough::curve(
                &[[0.0, 0.0], [80.0, 40.0], [160.0, -20.0], [90.0, 90.0], [0.0, 0.0]],
                &o,
            ),
            "path" => {
                o.preserve_vertices = true;
                use Seg::*;
                rough::path(
                    &[
                        M([30.0, 0.0]),
                        L([170.0, 0.0]),
                        Q([200.0, 0.0], [200.0, 30.0]),
                        L([200.0, 90.0]),
                        Q([200.0, 120.0], [170.0, 120.0]),
                        L([30.0, 120.0]),
                        Q([0.0, 120.0], [0.0, 90.0]),
                        L([0.0, 30.0]),
                        Q([0.0, 0.0], [30.0, 0.0]),
                    ],
                    &o,
                )
            }
            "linear" => {
                o.fill = None;
                o.single_stroke = true;
                rough::linear_path(&[[0.0, 0.0], [300.0, 40.0], [610.0, -20.0]], &o)
            }
            other => panic!("unknown shape {other}"),
        };
        let want = shape["sets"].as_array().unwrap();
        let mut problem = (want.len() != got.sets.len()).then(|| "set count".to_string());
        for (w, g) in want.iter().zip(&got.sets) {
            let kind = match g.kind {
                SetKind::Path => "path",
                SetKind::FillPath => "fillPath",
                SetKind::FillSketch => "fillSketch",
            };
            let (wo, go) = (w["ops"].as_array().unwrap(), numbers(&g.ops));
            if w["type"] != kind || wo.len() != go.len() {
                problem.get_or_insert(format!(
                    "{} x{} vs {kind} x{}",
                    w["type"],
                    wo.len(),
                    go.len()
                ));
                continue;
            }
            for (i, (a, b)) in wo.iter().zip(&go).enumerate() {
                let close = a[0] == b.0
                    && b.1.iter().enumerate().all(|(k, v)| {
                        (a[k + 1].as_f64().unwrap() - v).abs() < 1e-6
                    });
                if !close {
                    problem.get_or_insert(format!("{kind} op {i}: {a} vs {b:?}"));
                }
            }
        }
        if let Some(p) = problem {
            failures.push(format!("{name}: {p}"));
        }
    }
    assert!(failures.is_empty(), "{} differ:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn freehand_strokes_match_the_original() {
    let mut failures = vec![];
    for s in reference()["strokes"].as_array().unwrap() {
        let name = s["name"].as_str().unwrap();
        let input: Vec<Vec<f64>> = serde_json::from_value(s["input"].clone()).unwrap();
        let want: Vec<Pt> = serde_json::from_value(s["out"].clone()).unwrap();
        let pts: Vec<Pt> = input.iter().map(|p| [p[0], p[1]]).collect();
        let got = if name.starts_with("variable") {
            let pressures: Vec<f64> = input.iter().filter_map(|p| p.get(2).copied()).collect();
            let p = (s["sim"] == false).then_some(&pressures[..]);
            freehand::variable_outline(&pts, p, 1.0, 0.5)
        } else {
            freehand::constant_centerline(&pts, 0.5)
        };
        let far = got
            .iter()
            .zip(&want)
            .position(|(a, b)| (a[0] - b[0]).abs() > 1e-6 || (a[1] - b[1]).abs() > 1e-6);
        if got.len() != want.len() || far.is_some() {
            failures.push(format!("{name}: {} vs {} points, first at {far:?}", got.len(), want.len()));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}
