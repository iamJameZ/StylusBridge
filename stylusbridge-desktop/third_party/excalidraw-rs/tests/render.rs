//! Renders a drawing with every kind of element and style.
//! The images are written to target/ to look at.

use excalidraw_rs::export::{self, Settings};
use excalidraw_rs::model::Scene;
use serde_json::{Value, json};

fn el(kind: &str, x: f64, y: f64, w: f64, h: f64, more: Value) -> Value {
    let mut v = json!({"id": format!("{kind}{x}-{y}"), "type": kind, "x": x, "y": y, "width": w, "height": h, "seed": 1968410350, "strokeColor": "#1e1e1e", "backgroundColor": "transparent", "fillStyle": "hachure", "strokeWidth": 2, "strokeStyle": "solid", "roughness": 1, "opacity": 100, "angle": 0});
    v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    v
}

pub fn gallery() -> Scene {
    let mut e = vec![];
    for (i, fill) in ["hachure", "cross-hatch", "zigzag", "solid"].iter().enumerate() {
        let x = i as f64 * 170.0;
        let round = if i % 2 == 0 { json!({"type": 3}) } else { Value::Null };
        e.push(el("rectangle", x, 0.0, 140.0, 90.0, json!({"backgroundColor": "#ffc9c9", "fillStyle": fill, "roundness": round})));
        e.push(el("ellipse", x, 120.0, 140.0, 90.0, json!({"backgroundColor": "#b2f2bb", "fillStyle": fill, "roughness": i % 3})));
        e.push(el("diamond", x, 240.0, 140.0, 90.0, json!({"backgroundColor": "#a5d8ff", "fillStyle": fill, "strokeStyle": (["solid", "dashed", "dotted", "solid"][i]), "roundness": if i % 2 == 0 { json!({"type": 2}) } else { Value::Null }})));
    }
    let heads = ["arrow", "bar", "circle", "circle_outline", "triangle", "triangle_outline", "diamond", "diamond_outline", "cardinality_one", "cardinality_many", "cardinality_one_or_many", "cardinality_exactly_one", "cardinality_zero_or_one", "cardinality_zero_or_many"];
    for (i, h) in heads.iter().enumerate() {
        let (x, y) = ((i % 4) as f64 * 170.0, 370.0 + (i / 4) as f64 * 50.0);
        e.push(el("arrow", x, y, 130.0, 20.0, json!({"points": [[0, 0], [130, 20]], "startArrowhead": null, "endArrowhead": h})));
    }
    e.push(el("arrow", 0.0, 580.0, 200.0, 60.0, json!({"points": [[0, 0], [100, 60], [200, 0]], "endArrowhead": "arrow", "roundness": {"type": 2}, "boundElements": [{"id": "label", "type": "text"}]})));
    e.push(el("text", 70.0, 610.0, 60.0, 25.0, json!({"id": "label", "text": "label", "containerId": "arrow0-580", "fontSize": 20, "fontFamily": 5, "textAlign": "center"})));
    e.push(el("arrow", 250.0, 580.0, 160.0, 60.0, json!({"points": [[0, 0], [80, 0], [80, 60], [160, 60]], "elbowed": true, "endArrowhead": "arrow"})));
    e.push(el("line", 450.0, 570.0, 120.0, 80.0, json!({"points": [[0, 0], [120, 20], [60, 80], [0, 0]], "backgroundColor": "#ffec99", "fillStyle": "solid"})));
    let wave: Vec<_> = (0..60).map(|i| [i as f64 * 3.0, 20.0 * (i as f64 / 5.0).sin()]).collect();
    e.push(el("freedraw", 0.0, 700.0, 177.0, 40.0, json!({"points": wave, "simulatePressure": true, "pressures": []})));
    e.push(el("freedraw", 220.0, 700.0, 177.0, 40.0, json!({"points": wave, "strokeWidth": 1, "strokeOptions": {"variability": "constant", "streamline": 0.5}, "strokeColor": "#e03131"})));
    e.push(el("ellipse", 450.0, 670.0, 80.0, 80.0, json!({"arc": {"start": 0.5, "sweep": 4.0}, "backgroundColor": "#d0bfff", "fillStyle": "solid"})));
    for (i, (font, text)) in [(5, "Hand-drawn Žluťoučký"), (6, "Normal Привет"), (8, "Code fn main()"), (1, "Virgil"), (7, "Lilita"), (2, "Arial مرحبا"), (5, "漢字 🙂 日本"), (5, "👩‍💻 👍🏽 ❤️ 🇫🇷 1️⃣ 🫠")].iter().enumerate() {
        e.push(el("text", 700.0, i as f64 * 40.0, 200.0, 25.0, json!({"text": text, "fontSize": 24, "fontFamily": font})));
    }
    e.push(el("rectangle", 720.0, 330.0, 140.0, 90.0, json!({"angle": 0.5, "backgroundColor": "#1971c2", "fillStyle": "solid", "opacity": 40})));
    e.push(el("stickynote", 720.0, 480.0, 100.0, 100.0, json!({"backgroundColor": "#ffdf6b"})));
    e.push(el("embeddable", 850.0, 480.0, 120.0, 100.0, json!({"link": "https://example.com"})));
    e.push(el("frame", 720.0, 640.0, 150.0, 90.0, json!({"id": "frame", "name": "My frame"})));
    e.push(el("ellipse", 820.0, 660.0, 100.0, 50.0, json!({"frameId": "frame", "backgroundColor": "#ff8787"})));
    let text = json!({"type": "excalidraw", "version": 2, "elements": e, "appState": {"viewBackgroundColor": "#ffffff"}, "files": {}}).to_string();
    Scene::parse(&text).unwrap()
}

#[test]
fn renders_png_and_svg_alike() {
    let s = gallery();
    let dir = env!("CARGO_TARGET_TMPDIR");
    for dark in [false, true] {
        let set = Settings { scale: 1.5, dark, ..Default::default() };
        let png = export::png(&s.elements, &s.files, s.background(), &set).unwrap();
        let svg = export::svg(&s.elements, &s.files, s.background(), &set, None).unwrap();
        std::fs::write(format!("{dir}/gallery-{dark}.png"), &png).unwrap();
        std::fs::write(format!("{dir}/gallery-{dark}.svg"), &svg).unwrap();

        // an independent renderer has to see the same picture in the SVG
        let tree = resvg::usvg::Tree::from_str(&svg, &Default::default(), &Default::default()).expect("valid SVG");
        let ours = tiny_skia::Pixmap::decode_png(&png).unwrap();
        let mut theirs = resvg::tiny_skia::Pixmap::new(ours.width(), ours.height()).unwrap();
        resvg::render(&tree, Default::default(), &mut theirs.as_mut());
        let differing = ours
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .zip(theirs.data().as_chunks::<4>().0)
            .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 60))
            .count();
        let share = differing as f64 / (ours.width() * ours.height()) as f64;
        assert!(share < 0.002, "{:.3}% of pixels differ", share * 100.0);
    }
}

#[test]
fn saving_keeps_what_was_loaded() {
    let s = gallery();
    let again = Scene::parse(&s.to_file()).unwrap();
    assert_eq!(s.elements, again.elements);
    let odd = r##"{"type":"excalidraw","version":2,"elements":[
        {"id":"a","type":"hologram","x":1,"y":2,"width":3,"height":4,"depth":9},
        {"id":"b","type":"arrow","x":0,"y":0,"width":5,"height":5,"points":[[0,0],[5,5]],"endArrowhead":null,"customData":{"k":1}},
        {"id":"c","type":"arrow","x":0,"y":0,"width":5,"height":5,"points":[[0,0],[5,5]]},
        {"id":"d","type":"rectangle","isDeleted":true}]}"##;
    let s = Scene::parse(odd).unwrap();
    assert_eq!(s.elements.len(), 3, "deleted elements are dropped");
    let v: Value = serde_json::from_str(&s.to_file()).unwrap();
    assert_eq!(v["elements"][0]["type"], "hologram");
    assert_eq!(v["elements"][0]["depth"], 9);
    assert_eq!(v["elements"][1]["customData"]["k"], 1);
    assert!(v["elements"][1].as_object().unwrap()["endArrowhead"].is_null());
    assert_eq!(v["elements"][2]["endArrowhead"], "arrow");
    assert!(Scene::parse("{}").is_err() && Scene::parse("nonsense").is_err());
}

/// Slides with a bit of everything, two of them of another shape.
fn deck() -> Scene {
    let mut e = vec![];
    let mut slide = |id: &str, name: &str, x: f64, w: f64, h: f64, inside: Vec<Value>| {
        for mut v in inside {
            v["x"] = json!(v["x"].as_f64().unwrap() + x);
            v["frameId"] = json!(id);
            e.push(v);
        }
        e.push(el("frame", x, 0.0, w, h, json!({"id": id, "name": name})));
    };
    let label = |of: &str, x: f64, y: f64, w: f64, h: f64, text: &str, more: Value| {
        let mut m = json!({"id": format!("in-{of}"), "text": text, "originalText": text, "containerId": of, "fontSize": 20, "fontFamily": 5, "textAlign": "center", "verticalAlign": "middle", "lineHeight": 1.25});
        m.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        el("text", x, y, w, h, m)
    };
    let bound = |of: &str| json!([{"id": format!("in-{of}"), "type": "text"}]);
    let text = |x: f64, y: f64, w: f64, font: i64, size: f64, s: &str, more: Value| {
        let h = size * 1.25 * s.split('\n').count() as f64;
        let mut m = json!({"id": s, "text": s, "originalText": s, "fontSize": size, "fontFamily": font, "lineHeight": 1.25, "autoResize": true});
        m.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        el("text", x, y, w, h, m)
    };
    slide("f1", "Shapes & <texts>", 0.0, 800.0, 450.0, vec![
        text(40.0, 20.0, 330.0, 5, 36.0, "Shapes & <texts>", json!({})),
        el("rectangle", 40.0, 90.0, 200.0, 100.0, json!({"id": "a", "roundness": {"type": 3}, "backgroundColor": "#a5d8ff", "fillStyle": "solid", "boundElements": bound("a")})),
        label("a", 100.0, 127.5, 80.0, 25.0, "Solid fill", json!({})),
        el("diamond", 300.0, 80.0, 200.0, 120.0, json!({"id": "b", "backgroundColor": "#ffc9c9", "boundElements": bound("b")})),
        label("b", 365.0, 115.0, 70.0, 50.0, "Two\nlines", json!({"strokeColor": "#e03131"})),
        el("ellipse", 560.0, 80.0, 200.0, 120.0, json!({"id": "c", "backgroundColor": "#b2f2bb", "fillStyle": "cross-hatch", "strokeStyle": "dashed", "boundElements": bound("c")})),
        label("c", 630.0, 127.5, 60.0, 25.0, "Dashed", json!({})),
        el("rectangle", 60.0, 270.0, 160.0, 90.0, json!({"id": "d", "angle": 0.4, "strokeStyle": "dotted", "boundElements": bound("d")})),
        label("d", 110.0, 302.5, 60.0, 25.0, "Turned", json!({"angle": 0.4})),
        el("rectangle", 300.0, 260.0, 200.0, 130.0, json!({"id": "e", "backgroundColor": "#ffec99", "fillStyle": "solid", "opacity": 50, "boundElements": bound("e")})),
        label("e", 305.0, 265.0, 90.0, 25.0, "Half there", json!({"textAlign": "left", "verticalAlign": "top", "opacity": 50})),
        el("stickynote", 590.0, 250.0, 150.0, 150.0, json!({"id": "n", "backgroundColor": "#ffdf6b", "boundElements": bound("n")})),
        label("n", 620.0, 300.0, 90.0, 50.0, "A sticky\nnote", json!({})),
        el("ellipse", 740.0, 400.0, 120.0, 80.0, json!({"backgroundColor": "#ff8787", "fillStyle": "solid"})),
    ]);
    let wave: Vec<_> = (0..60).map(|i| [i as f64 * 4.0, 30.0 * (i as f64 / 5.0).sin()]).collect();
    let mut lines = vec![
        el("arrow", 40.0, 60.0, 220.0, 0.0, json!({"id": "l", "points": [[0, 0], [220, 0]], "endArrowhead": "arrow", "boundElements": bound("l")})),
        label("l", 125.0, 47.5, 50.0, 25.0, "label", json!({})),
        el("arrow", 320.0, 40.0, 200.0, 60.0, json!({"points": [[0, 0], [100, 60], [200, 0]], "endArrowhead": "triangle", "startArrowhead": "circle_outline", "roundness": {"type": 2}})),
        el("arrow", 580.0, 40.0, 160.0, 60.0, json!({"points": [[0, 0], [80, 0], [80, 60], [160, 60]], "elbowed": true, "endArrowhead": "diamond_outline", "strokeColor": "#1971c2"})),
        el("line", 40.0, 160.0, 160.0, 100.0, json!({"points": [[0, 0], [160, 20], [80, 100], [0, 0]], "backgroundColor": "#d0bfff", "fillStyle": "solid"})),
        el("freedraw", 260.0, 200.0, 236.0, 60.0, json!({"points": wave, "simulatePressure": true})),
        el("freedraw", 530.0, 200.0, 236.0, 60.0, json!({"points": wave, "strokeOptions": {"variability": "constant", "streamline": 0.5}, "strokeColor": "#e03131", "opacity": 60})),
    ];
    for (i, (font, s)) in [(6, "Nunito, wide letters"), (8, "let code = main();"), (7, "Lilita One title"), (2, "Arial مرحبا"), (5, "漢字 日本"), (5, "Handwriting again, and longer")].iter().enumerate() {
        let w = excalidraw_rs::text::line_width(*font, 24.0, s);
        lines.push(text(40.0 + (i % 2) as f64 * 380.0, 300.0 + (i / 2) as f64 * 42.0, w, *font, 24.0, s, json!({})));
    }
    slide("f2", "Lines", 900.0, 800.0, 450.0, lines);
    slide("f3", "Tall", 1800.0, 300.0, 500.0, vec![
        text(30.0, 30.0, 240.0, 5, 28.0, "Centred\nlines of text", json!({"textAlign": "center", "autoResize": false})),
        el("image", 50.0, 150.0, 200.0, 120.0, json!({"fileId": "png", "roundness": {"type": 3}, "scale": [-1, 1]})),
        el("image", 50.0, 300.0, 200.0, 120.0, json!({"fileId": "jpg", "angle": 0.2, "crop": {"x": 0, "y": 0, "width": 40, "height": 40, "naturalWidth": 80, "naturalHeight": 40}})),
    ]);
    slide("f4", "Empty", 2200.0, 800.0, 450.0, vec![]);
    // half red, half blue with a see-through corner
    let picture = |alpha: bool| image::RgbaImage::from_fn(80, 40, |x, y| {
        image::Rgba([if x < 40 { 230 } else { 20 }, 40, if x < 40 { 20 } else { 230 }, if alpha && x < 20 && y < 20 { 0 } else { 255 }])
    });
    let file = |img: image::DynamicImage, kind: image::ImageFormat| {
        let mut b = std::io::Cursor::new(vec![]);
        img.write_to(&mut b, kind).unwrap();
        use base64::Engine;
        let mime = kind.to_mime_type();
        json!({"mimeType": mime, "id": mime, "dataURL": format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(b.into_inner()))})
    };
    let files = json!({
        "png": file(picture(true).into(), image::ImageFormat::Png),
        "jpg": file(image::DynamicImage::from(picture(false)).into_rgb8().into(), image::ImageFormat::Jpeg),
    });
    let text = json!({"type": "excalidraw", "version": 2, "elements": e, "appState": {"viewBackgroundColor": "#ffffff"}, "files": files}).to_string();
    Scene::parse(&text).unwrap()
}

#[test]
fn frames_become_pages() {
    let dir = env!("CARGO_TARGET_TMPDIR");
    let s = deck();
    std::fs::write(format!("{dir}/deck.excalidraw"), s.to_file()).unwrap();
    let images = Default::default();
    for dark in [false, true] {
        let cx = excalidraw_rs::raster::Context { dark, canvas: s.background(), files: &s.files, images: &images };
        let one = export::pages(&s.elements, "deck", &Settings { each_frame: false, ..Default::default() }, &cx).unwrap();
        assert_eq!(one.len(), 1);
        for paper in [export::Paper::AsDrawn, export::Paper::A4] {
            let pdf = excalidraw_rs::pdf::pdf(&one, "one", Settings { paper, landscape: true, ..Default::default() }.page_size(), true, &cx);
            std::fs::write(format!("{dir}/deck-one-{paper:?}-{dark}.pdf"), pdf).unwrap();
        }
        std::fs::write(format!("{dir}/deck-one-{dark}.pptx"), excalidraw_rs::pptx::pptx(&one, true, false, &cx).unwrap()).unwrap();
        let pages = export::pages(&s.elements, "deck", &Settings::default(), &cx).unwrap();
        let names: Vec<_> = pages.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Shapes & <texts>", "Lines", "Tall", "Empty"]);

        let pdf = excalidraw_rs::pdf::pdf(&pages, "Dëck", None, true, &cx);
        std::fs::write(format!("{dir}/deck-{dark}.pdf"), &pdf).unwrap();
        let find = |s: &str| pdf.windows(s.len()).filter(|w| *w == s.as_bytes()).count();
        assert_eq!((find("/Type /Page "), find("/Count 4"), find("/DCTDecode")), (4, 1, 1));
        assert_eq!((find("/MediaBox [0 0 600 337.5]"), find("/MediaBox [0 0 225 375]")), (3, 1));
        // the table at the end says where each object starts
        let table: usize = String::from_utf8_lossy(&pdf).split("startxref\n").nth(1).unwrap().lines().next().unwrap().parse().unwrap();
        let table = std::str::from_utf8(&pdf[table..]).unwrap();
        for (i, l) in table.lines().skip(3).take_while(|l| l.ends_with(" n ")).enumerate() {
            let at: usize = l[..10].parse().unwrap();
            assert!(pdf[at..].starts_with(format!("{} 0 obj", i + 1).as_bytes()));
        }

        let file = excalidraw_rs::pptx::pptx(&pages, true, false, &cx).unwrap();
        std::fs::write(format!("{dir}/deck-{dark}.pptx"), &file).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
        let names: Vec<String> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
        let mut read = |n: &str| std::io::read_to_string(zip.by_name(n).unwrap()).unwrap();
        for n in names.iter().filter(|n| n.ends_with(".xml") || n.ends_with(".rels")) {
            let xml = read(n);
            let options = resvg::usvg::roxmltree::ParsingOptions::default();
            let doc = resvg::usvg::roxmltree::Document::parse_with_options(&xml, options).unwrap_or_else(|e| panic!("{n}: {e}"));
            let mut ids: Vec<_> = doc.descendants().filter(|e| n.contains("slides/slide") && e.tag_name().name() == "cNvPr").filter_map(|e| e.attribute("id")).collect();
            let all = ids.len();
            ids.sort();
            ids.dedup();
            assert_eq!(ids.len(), all, "{n}");
        }
        let one = read("ppt/slides/slide1.xml");
        // what's written in a shape is a part of it, and nothing else is a text box
        assert_eq!((one.matches("txBox").count(), one.matches("<p:txBody>").count()), (1, 7));
        assert!(one.contains("Shapes &amp; &lt;texts&gt;") && one.contains("<a:t>Turned</a:t>"));
        assert!(read("ppt/presentation.xml").contains("cx=\"12192000\" cy=\"6858000\""));
        assert_eq!(names.iter().filter(|n| n.contains("/media/")).count(), 2);

        // or a picture for each slide that has something on it
        let file = excalidraw_rs::pptx::pptx(&pages, true, true, &cx).unwrap();
        std::fs::write(format!("{dir}/deck-images-{dark}.pptx"), &file).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
        let mut one = std::io::read_to_string(zip.by_name("ppt/slides/slide1.xml").unwrap()).unwrap();
        assert_eq!((one.matches("<p:pic>").count(), one.matches("<p:sp>").count()), (1, 0));
        assert!(one.contains("descr=\"Shapes &amp; &lt;texts&gt;. Solid fill. Two lines."), "{one}");
        one = std::io::read_to_string(zip.by_name("ppt/slides/slide4.xml").unwrap()).unwrap();
        assert!(!one.contains("<p:pic>"));
        let mut bytes = vec![];
        std::io::Read::read_to_end(&mut zip.by_name("ppt/media/image3.png").unwrap(), &mut bytes).unwrap();
        let tall = image::load_from_memory(&bytes).unwrap();
        assert_eq!((tall.width(), tall.height()), (1536, 2560));
    }
    // without frames it's all on one page
    let g = Scene::parse(&json!({"type": "excalidraw", "elements": [el("rectangle", 0.0, 0.0, 100.0, 50.0, json!({}))]}).to_string()).unwrap();
    let cx = excalidraw_rs::raster::Context { dark: false, canvas: g.background(), files: &g.files, images: &images };
    assert_eq!(export::pages(&g.elements, "one", &Settings::default(), &cx).unwrap().len(), 1);
    assert!(export::pages(&[], "none", &Settings::default(), &cx).is_err());
    let mut g = gallery();
    g.elements.retain(|e| e.kind != excalidraw_rs::model::Kind::Frame);
    let pages = export::pages(&g.elements, "All kinds", &Settings::default(), &cx).unwrap();
    std::fs::write(format!("{dir}/gallery.pdf"), excalidraw_rs::pdf::pdf(&pages, "All kinds", None, true, &cx)).unwrap();
    std::fs::write(format!("{dir}/gallery.pptx"), excalidraw_rs::pptx::pptx(&pages, true, false, &cx).unwrap()).unwrap();
}

/// The direction that was chosen for a text is in all the files, and in none if there's none.
#[test]
fn exports_have_the_direction() {
    let images = Default::default();
    let made = |custom: Value| {
        let text = "WhatsApp رسالة.";
        let e = el("text", 0.0, 0.0, 200.0, 25.0, json!({"text": text, "originalText": text, "fontSize": 20, "fontFamily": 5, "customData": custom}));
        let s = Scene::parse(&json!({"type": "excalidraw", "elements": [e]}).to_string()).unwrap();
        let cx = excalidraw_rs::raster::Context { dark: false, canvas: s.background(), files: &s.files, images: &images };
        let pages = export::pages(&s.elements, "one", &Settings::default(), &cx).unwrap();
        let file = excalidraw_rs::pptx::pptx(&pages, true, false, &cx).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
        let slide = std::io::read_to_string(zip.by_name("ppt/slides/slide1.xml").unwrap()).unwrap();
        let ink = format!("{:?}", excalidraw_rs::shape::draw(&s.elements[0], false, "#ffffff"));
        (slide.contains("rtl=\"1\""), ink, s.to_file())
    };
    let (none, ltr, rtl) = (made(json!({})), made(json!({"textDirection": "ltr"})), made(json!({"textDirection": "rtl"})));
    assert_eq!((none.0, ltr.0, rtl.0), (false, false, true));
    assert!(none.1 == ltr.1 && ltr.1 != rtl.1);
    assert!(rtl.2.contains("textDirection") && !none.2.contains("textDirection"));
}
