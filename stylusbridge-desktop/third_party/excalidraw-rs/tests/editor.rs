use excalidraw_rs::editor::*;
use excalidraw_rs::geom::*;
use excalidraw_rs::model::*;
use excalidraw_rs::shape;

fn near(a: Pt, b: Pt, tolerance: f64) -> bool {
    dist(a, b) <= tolerance
}

fn add_shape(ed: &mut Editor, kind: Kind, x: f64, y: f64, w: f64, h: f64) -> String {
    let mut e = ed.new_element(kind, [x, y]);
    (e.width, e.height) = (w, h);
    ed.add(e)
}

fn add_arrow(ed: &mut Editor, a: Pt, b: Pt) -> String {
    let e = ed.new_element(Kind::Arrow, a);
    let id = ed.add(e);
    ed.edit(&id, |e| set_global_points(e, &[a, b]));
    ed.move_point(&id, 0, a, Some(Attach { reach: 10.0, midpoints: true, aim: Aim::Along, mouse: None }));
    ed.move_point(&id, 1, b, Some(Attach { reach: 10.0, midpoints: true, aim: Aim::Along, mouse: None }));
    id
}

fn ids(list: &[&String]) -> Ids {
    list.iter().map(|s| s.to_string()).collect()
}

fn ends(ed: &Editor, id: &str) -> (Pt, Pt) {
    let p = global_points(ed.get(id).unwrap());
    (p[0], p[p.len() - 1])
}

#[test]
fn undo_and_redo_restore_the_scene() {
    let mut ed = Editor::default();
    let a = add_shape(&mut ed, Kind::Rectangle, 0.0, 0.0, 10.0, 10.0);
    ed.commit();
    ed.commit();
    ed.selected = ids(&[&a]);
    ed.nudge([5.0, 0.0]);
    ed.commit();
    assert!(ed.is_dirty());
    ed.undo();
    assert_eq!(ed.get(&a).unwrap().x, 0.0);
    ed.undo();
    assert!(ed.elements().is_empty() && !ed.can_undo() && !ed.is_dirty());
    ed.redo();
    ed.redo();
    assert_eq!(ed.get(&a).unwrap().x, 5.0);
    assert!(!ed.can_redo());
}

#[test]
fn arrows_follow_the_shapes_they_are_attached_to() {
    for kind in [Kind::Rectangle, Kind::Ellipse, Kind::Diamond] {
        let mut ed = Editor::default();
        let a = add_shape(&mut ed, kind.clone(), 0.0, 0.0, 100.0, 100.0);
        let b = add_shape(&mut ed, kind.clone(), 300.0, 0.0, 100.0, 100.0);
        let arrow = add_arrow(&mut ed, [105.0, 50.0], [295.0, 50.0]);
        // stops 6px (gap plus half a stroke) in front of the outlines
        let (s, e) = ends(&ed, &arrow);
        // of which a diamond's have round corners
        let r = if kind == Kind::Diamond { 3.1 } else { 0.0 };
        assert!(near(s, [106.0 - r, 50.0], 0.3) && near(e, [294.0 + r, 50.0], 0.3), "{kind:?}: {s:?} {e:?}");
        assert_eq!(ed.get(&b).unwrap().bound_elements.as_ref().unwrap()[0].id, arrow);

        let from = ed.elements().to_vec();
        ed.translate(&from, &ids(&[&b]), [0.0, 300.0]);
        let (s, e) = ends(&ed, &arrow);
        assert!(s[1] > 55.0 && e[1] > 250.0 && e[1] < 350.0, "{kind:?}: {s:?} {e:?}");

        ed.delete(&ids(&[&b]));
        let el = ed.get(&arrow).unwrap();
        assert!(el.end_binding.is_none() && el.start_binding.is_some());
        assert!(ed.get(&a).unwrap().bound_elements.as_ref().unwrap().len() == 1);
    }
}

#[test]
fn dragging_an_attached_arrow_away_detaches_it() {
    let mut ed = Editor::default();
    let a = add_shape(&mut ed, Kind::Rectangle, 0.0, 0.0, 100.0, 100.0);
    let arrow = add_arrow(&mut ed, [50.0, 50.0], [350.0, 50.0]);
    let from = ed.elements().to_vec();
    ed.translate(&from, &ids(&[&arrow]), [0.0, 200.0]);
    assert!(ed.get(&arrow).unwrap().start_binding.is_none());
    assert!(ed.get(&a).unwrap().bound_elements.as_ref().unwrap().is_empty());
    // together with the shape, it stays attached and keeps its form
    ed.translate(&from, &ids(&[&a, &arrow]), [0.0, 200.0]);
    assert!(ed.get(&arrow).unwrap().start_binding.is_some());
    assert!(near(ends(&ed, &arrow).1, [350.0, 250.0], 0.01));
}

#[test]
fn arrow_ends_are_drawn_to_the_middles_of_sides() {
    let how = |midpoints| Some(Attach { reach: 10.0, midpoints, aim: Aim::Along, mouse: None });
    let mut ed = Editor::default();
    let a = add_shape(&mut ed, Kind::Rectangle, 0.0, 0.0, 200.0, 100.0);
    ed.edit(&a, |e| e.roundness = None);
    let arrow = add_arrow(&mut ed, [400.0, 57.0], [205.0, 56.0]);
    let aim = |ed: &Editor| ed.get(&arrow).unwrap().end_binding.as_ref().unwrap().fixed_point.unwrap();
    assert!(near(aim(&ed), [1.0, 0.5], 0.001), "{:?}", aim(&ed));
    let end = ends(&ed, &arrow).1;
    assert!((end[1] - 50.0).abs() < 1.0 && end[0] > 200.0, "{end:?}");
    // neither from further away, from inside nor when it's off
    for (p, on) in [([205.0, 75.0], true), ([195.0, 54.0], true), ([205.0, 56.0], false)] {
        ed.move_point(&arrow, 1, p, how(on));
        assert!((aim(&ed)[1] - 0.5).abs() > 0.02, "{p:?} {:?}", aim(&ed));
    }

    // elbow arrows are from anywhere in line with it, and leave from that side
    ed.edit(&arrow, |e| e.elbowed = Some(true));
    ed.move_point(&arrow, 1, [102.0, 20.0], how(true));
    assert!(near(aim(&ed), [0.5, -0.06], 0.001), "{:?}", aim(&ed));
    let end = ends(&ed, &arrow).1;
    assert!((end[0] - 100.0).abs() < 0.1 && end[1] < 0.0, "{end:?}");

    // a diamond has them at its corners, which turn with it
    let mut d = ed.new_element(Kind::Diamond, [0.0, 0.0]);
    (d.width, d.height, d.roundness) = (100.0, 60.0, None);
    assert_eq!(midpoints(&d), [[100.0, 30.0], [50.0, 60.0], [0.0, 30.0], [50.0, 0.0]]);
    d.angle = std::f64::consts::FRAC_PI_2;
    assert!(near(midpoints(&d)[0], [50.0, 80.0], 1e-6));
}

#[test]
fn arrows_attach_to_the_shape_that_is_meant() {
    let mut ed = Editor::default();
    let small = add_shape(&mut ed, Kind::Rectangle, 40.0, 40.0, 60.0, 60.0);
    let big = add_shape(&mut ed, Kind::Rectangle, 0.0, 0.0, 200.0, 200.0);
    // the big one is hollow and in front
    let at = |ed: &Editor, p| ed.bind_target(p, 10.0, "");
    assert_eq!(at(&ed, [70.0, 70.0]).as_ref(), Some(&small));
    assert_eq!(at(&ed, [196.0, 100.0]).as_ref(), Some(&big));
    ed.edit(&big, |e| e.background_color = "#ffc9c9".into());
    assert_eq!(at(&ed, [70.0, 70.0]).as_ref(), Some(&big));
    ed.edit(&big, |e| e.locked = true);
    assert_eq!(at(&ed, [70.0, 70.0]), None);
}

#[test]
fn elbow_arrows_have_right_angles_only() {
    let mut ed = Editor::default();
    ed.style.arrow = ArrowType::Elbow;
    add_shape(&mut ed, Kind::Rectangle, 0.0, 0.0, 100.0, 100.0);
    let b = add_shape(&mut ed, Kind::Ellipse, 300.0, 200.0, 100.0, 100.0);
    let arrow = add_arrow(&mut ed, [50.0, 50.0], [350.0, 250.0]);
    for d in [[0.0, 0.0], [-100.0, 400.0], [-600.0, -300.0]] {
        let from = ed.elements().to_vec();
        ed.translate(&from, &ids(&[&b]), d);
        for w in global_points(ed.get(&arrow).unwrap()).windows(2) {
            assert!((w[0][0] - w[1][0]).abs() < 1e-6 || (w[0][1] - w[1][1]).abs() < 1e-6, "{w:?}");
        }
    }
}

#[test]
fn resizing_keeps_the_opposite_corner_in_place() {
    for angle in [0.0, 0.7, 3.5] {
        for h in Handle::ALL {
            let mut ed = Editor::default();
            let id = add_shape(&mut ed, Kind::Rectangle, 100.0, 100.0, 80.0, 60.0);
            ed.edit(&id, |e| e.angle = angle);
            let from = ed.elements().to_vec();
            let sel = ids(&[&id]);
            let corner = |ed: &Editor, (dx, dy): (i32, i32)| {
                let e = ed.get(&id).unwrap();
                let b = shape::unrotated_bounds(e);
                let c = b.center();
                let p = [c[0] + dx as f64 * b.width() / 2.0, c[1] + dy as f64 * b.height() / 2.0];
                rotate(p, c, e.angle)
            };
            let (dx, dy) = h.dir();
            let fixed = corner(&ed, (-dx, -dy));
            let grabbed = corner(&ed, (dx, dy));
            let to = add(grabbed, rotate([dx as f64 * 30.0, dy as f64 * 20.0], [0.0, 0.0], angle));
            ed.resize(&from, &sel, h, to, false, false);
            assert!(near(corner(&ed, (-dx, -dy)), fixed, 1e-6), "{h:?} at {angle}");
            assert!(near(corner(&ed, (dx, dy)), to, 1e-6), "{h:?} at {angle}");
        }
    }
}

#[test]
fn lines_mirror_when_resized_past_themselves() {
    let mut ed = Editor::default();
    let e = ed.new_element(Kind::Line, [0.0, 0.0]);
    let id = ed.add(e);
    ed.edit(&id, |e| set_global_points(e, &[[0.0, 0.0], [50.0, 100.0], [100.0, 0.0]]));
    ed.edit(&id, |e| e.roundness = None);
    let from = ed.elements().to_vec();
    ed.resize(&from, &ids(&[&id]), Handle::S, [50.0, -50.0], false, false);
    let p = global_points(ed.get(&id).unwrap());
    assert!(near(p[0], [0.0, 0.0], 1e-6) && near(p[1], [50.0, -50.0], 1e-6), "{p:?}");
}

#[test]
fn labels_stay_centred_and_grow_their_container() {
    let mut ed = Editor::default();
    let id = add_shape(&mut ed, Kind::Ellipse, 0.0, 0.0, 160.0, 60.0);
    let label = ed.ensure_label(&id).unwrap();
    assert_eq!(ed.ensure_label(&id).unwrap(), label, "there is only one label");
    ed.set_text(&label, "a label that takes quite a few lines to fit into this small ellipse");
    let (c, t) = (ed.get(&id).unwrap().clone(), ed.get(&label).unwrap().clone());
    assert!(c.height > 60.0 && t.shown_text().contains('\n'));
    assert!(near(shape::center(&c), shape::center(&t), 1.0));
    let from = ed.elements().to_vec();
    ed.rotate(&from, &ids(&[&id]), shape::center(&c), 1.0);
    ed.selected = ids(&[&id]);
    ed.nudge([100.0, 40.0]);
    let (c, t) = (ed.get(&id).unwrap(), ed.get(&label).unwrap());
    assert!(near(shape::center(c), shape::center(t), 1.0) && t.angle == c.angle);
    assert_eq!(ed.hit(shape::center(t), 1.0).unwrap(), id, "clicking the label hits the shape");
    ed.delete_selected();
    assert!(ed.elements().is_empty(), "the label goes with its container");
}

#[test]
fn copies_refer_to_each_other_not_the_originals() {
    let mut ed = Editor::default();
    let a = add_shape(&mut ed, Kind::Rectangle, 0.0, 0.0, 100.0, 100.0);
    let b = add_shape(&mut ed, Kind::Rectangle, 300.0, 0.0, 100.0, 100.0);
    let label = ed.ensure_label(&a).unwrap();
    ed.set_text(&label, "hi");
    let arrow = add_arrow(&mut ed, [50.0, 50.0], [350.0, 50.0]);
    ed.selected = ids(&[&a, &b, &arrow]);
    ed.group_selected();
    let originals: Vec<String> = ed.elements().iter().map(|e| e.id.clone()).collect();
    // through the clipboard, as a paste does
    let copied = Scene::parse(&ed.selection_scene().to_clipboard()).unwrap();
    ed.paste(&copied, [1000.0, 1000.0]);
    let new: Vec<_> = ed.elements()[4..].to_vec();
    assert_eq!(new.len(), 4);
    let json = serde_json::to_string(&new.iter().map(|e| e.to_json()).collect::<Vec<_>>()).unwrap();
    assert!(originals.iter().all(|id| !json.contains(id)), "a copy refers to an original");
    let copy = new.iter().find(|e| e.kind == Kind::Arrow).unwrap();
    assert!(copy.start_binding.is_some() && copy.end_binding.is_some());
    let first = ed.selected.iter().next().unwrap().clone();
    assert_eq!(ed.group_of(&first), ed.selected, "the copies are a group of their own");
    assert_eq!(ed.selected.len(), 3);
}

#[test]
fn order_moves_selection_with_its_label() {
    let mut ed = Editor::default();
    let a = add_shape(&mut ed, Kind::Rectangle, 0.0, 0.0, 50.0, 50.0);
    let label = ed.ensure_label(&a).unwrap();
    let b = add_shape(&mut ed, Kind::Rectangle, 0.0, 0.0, 50.0, 50.0);
    let c = add_shape(&mut ed, Kind::Rectangle, 0.0, 0.0, 50.0, 50.0);
    let order = |ed: &Editor| ed.elements().iter().map(|e| e.id.clone()).collect::<Vec<_>>();
    ed.selected = ids(&[&a]);
    ed.reorder(Order::Forward);
    assert_eq!(order(&ed), [&b, &a, &label, &c].map(String::clone));
    ed.reorder(Order::Front);
    assert_eq!(order(&ed), [&b, &c, &a, &label].map(String::clone));
    ed.reorder(Order::Back);
    assert_eq!(order(&ed), [&a, &label, &b, &c].map(String::clone));
}

#[test]
fn align_and_distribute() {
    let mut ed = Editor::default();
    let a = add_shape(&mut ed, Kind::Rectangle, 0.0, 0.0, 10.0, 10.0);
    let b = add_shape(&mut ed, Kind::Rectangle, 20.0, 50.0, 10.0, 10.0);
    let c = add_shape(&mut ed, Kind::Rectangle, 90.0, 80.0, 10.0, 10.0);
    ed.selected = ids(&[&a, &b, &c]);
    ed.distribute(true);
    assert_eq!(ed.get(&b).unwrap().x, 45.0);
    ed.align(Align::Top);
    assert!(ed.elements().iter().all(|e| e.y == 0.0));
}

#[test]
fn hollow_shapes_are_hit_at_the_outline_only() {
    let mut ed = Editor::default();
    let id = add_shape(&mut ed, Kind::Rectangle, 0.0, 0.0, 100.0, 100.0);
    assert!(ed.hit([50.0, 50.0], 5.0).is_none());
    assert!(ed.hit([102.0, 50.0], 5.0).is_some());
    ed.edit(&id, |e| e.background_color = "#ffc9c9".into());
    assert!(ed.hit([50.0, 50.0], 5.0).is_some());
    ed.set_locked(&ids(&[&id]), true);
    assert!(ed.hit([50.0, 50.0], 5.0).is_none());
}

#[test]
fn frames_carry_their_contents() {
    let mut ed = Editor::default();
    let a = add_shape(&mut ed, Kind::Rectangle, 10.0, 10.0, 20.0, 20.0);
    let f = add_shape(&mut ed, Kind::Frame, 0.0, 0.0, 100.0, 100.0);
    ed.fill_frame(&f);
    let from = ed.elements().to_vec();
    ed.translate(&from, &ids(&[&f]), [500.0, 0.0]);
    ed.update_frames(&ids(&[&f]), [550.0, 50.0]);
    assert_eq!(ed.get(&a).unwrap().x, 510.0);
    let from = ed.elements().to_vec();
    ed.translate(&from, &ids(&[&a]), [500.0, 0.0]);
    ed.update_frames(&ids(&[&a]), [1020.0, 20.0]);
    assert!(ed.get(&a).unwrap().frame_id.is_none());
}

#[test]
fn text_scales_by_its_corners_and_wraps_by_its_sides() {
    let mut ed = Editor::default();
    let e = ed.new_element(Kind::Text, [0.0, 0.0]);
    let id = ed.add(e);
    ed.set_text(&id, "some words to wrap");
    let e = ed.get(&id).unwrap().clone();
    let from = ed.elements().to_vec();
    ed.resize(&from, &ids(&[&id]), Handle::SE, [e.width * 2.0, e.height * 2.0], false, false);
    let big = ed.get(&id).unwrap();
    assert!((big.size() - 40.0).abs() < 0.01 && near([big.x, big.y], [0.0, 0.0], 0.01));
    ed.resize(&from, &ids(&[&id]), Handle::E, [e.width / 2.0, 0.0], false, false);
    let narrow = ed.get(&id).unwrap();
    assert!(narrow.shown_text().contains('\n') && narrow.size() == 20.0);
    assert!(near([narrow.x, narrow.y], [0.0, 0.0], 0.01), "{} {}", narrow.x, narrow.y);
}

fn add_text(ed: &mut Editor, s: &str, x: f64, y: f64) -> String {
    let e = ed.new_element(Kind::Text, [x, y]);
    let id = ed.add(e);
    ed.set_text(&id, s);
    id
}

#[test]
fn a_frame_goes_around_the_selection() {
    let mut ed = Editor::default();
    let under = add_shape(&mut ed, Kind::Rectangle, -200.0, 0.0, 50.0, 50.0);
    let a = add_shape(&mut ed, Kind::Rectangle, 0.0, 0.0, 100.0, 100.0);
    let label = ed.ensure_label(&a).unwrap();
    let within = add_shape(&mut ed, Kind::Ellipse, 120.0, 10.0, 20.0, 20.0);
    let above = add_shape(&mut ed, Kind::Rectangle, -200.0, 100.0, 50.0, 50.0);
    let b = add_shape(&mut ed, Kind::Rectangle, 200.0, 0.0, 100.0, 100.0);
    // half of it is outside
    let far = add_shape(&mut ed, Kind::Rectangle, 290.0, 50.0, 100.0, 100.0);
    ed.selected = ids(&[&a, &b]);
    assert_eq!(ed.frame_to_remove(), None);
    ed.wrap_in_frame();
    let frame = ed.selected.iter().next().unwrap().clone();
    let f = ed.get(&frame).unwrap();
    assert_eq!((f.x, f.y, f.width, f.height), (-16.0, -16.0, 332.0, 132.0));
    let order: Vec<&String> = ed.elements().iter().map(|e| &e.id).collect();
    assert_eq!(order, [&under, &a, &label, &within, &b, &frame, &above, &far]);
    let held = |ed: &Editor, id: &String| ed.get(id).unwrap().frame_id.clone();
    for id in [&a, &label, &within, &b] {
        assert_eq!(held(&ed, id), Some(frame.clone()));
    }
    assert_eq!((held(&ed, &far), held(&ed, &under)), (None, None));

    // with all of what's in it selected it's taken away
    ed.select_inside(&frame);
    assert_eq!(ed.selected, ids(&[&a, &within, &b]));
    assert_eq!(ed.frame_to_remove(), Some(frame.clone()));
    ed.selected.remove(&within);
    assert_eq!(ed.frame_to_remove(), None);
    ed.selected.insert(within.clone());
    ed.remove_frame();
    assert!(ed.get(&frame).is_none() && held(&ed, &label).is_none());
    assert_eq!(ed.selected, ids(&[&a, &within, &b]));

    // or emptied, and stays
    ed.wrap_in_frame();
    let frame = ed.selected.iter().next().unwrap().clone();
    ed.empty_frame(&frame);
    assert!(ed.elements().iter().all(|e| e.frame_id.is_none()));
    assert_eq!(ed.selected, ids(&[&frame]));
}

#[test]
fn a_frame_takes_whole_groups_and_fits_pictures() {
    let mut ed = Editor::default();
    let a = add_shape(&mut ed, Kind::Rectangle, 0.0, 0.0, 100.0, 100.0);
    let c = add_shape(&mut ed, Kind::Rectangle, 10.0, 10.0, 20.0, 20.0);
    let d = add_shape(&mut ed, Kind::Rectangle, 300.0, 10.0, 20.0, 20.0);
    // a group that reaches out of it stays out
    ed.selected = ids(&[&c, &d]);
    ed.group_selected();
    ed.selected = ids(&[&a]);
    ed.wrap_in_frame();
    assert_eq!(ed.elements().iter().filter(|e| e.frame_id.is_some()).count(), 1);

    let mut ed = Editor::default();
    let picture = add_shape(&mut ed, Kind::Image, 0.0, 0.0, 200.0, 100.0);
    let mark = add_shape(&mut ed, Kind::Ellipse, 50.0, 50.0, 20.0, 20.0);
    ed.selected = ids(&[&picture, &mark]);
    ed.wrap_in_frame();
    let f = ed.selection()[0].clone();
    assert_eq!((f.x, f.y, f.width, f.height), (0.0, 0.0, 200.0, 100.0));

    // one that's selected in an open group leaves it
    let mut ed = Editor::default();
    let a = add_shape(&mut ed, Kind::Rectangle, 0.0, 0.0, 100.0, 100.0);
    let b = add_shape(&mut ed, Kind::Rectangle, 300.0, 0.0, 100.0, 100.0);
    ed.selected = ids(&[&a, &b]);
    ed.group_selected();
    ed.open_group = ed.get(&a).unwrap().group_ids.last().cloned();
    ed.selected = ids(&[&a]);
    ed.wrap_in_frame();
    assert!(ed.get(&a).unwrap().group_ids.is_empty() && ed.open_group.is_none());
}

#[test]
fn a_text_gets_a_box_and_leaves_it() {
    let mut ed = Editor::default();
    let t = add_text(&mut ed, "some words", 300.0, 100.0);
    let before = ed.get(&t).unwrap().clone();
    let arrow = add_arrow(&mut ed, [100.0, before.y + 10.0], [before.x - 4.0, before.y + before.height / 2.0]);
    let bound = |ed: &Editor| ed.get(&arrow).unwrap().end_binding.as_ref().map(|b| b.element_id.clone());
    assert_eq!(bound(&ed), Some(t.clone()));
    ed.edit(&t, |e| (e.stroke_color, e.angle) = ("#e03131".into(), 0.4));
    ed.selected = ids(&[&t]);
    ed.wrap_texts();
    let c = ed.selection()[0].clone();
    let now = ed.get(&t).unwrap().clone();
    assert_eq!((c.kind.clone(), c.stroke_color.as_str(), c.angle), (Kind::Rectangle, "#e03131", 0.4));
    assert_eq!((now.text.clone(), now.container_id.clone()), (before.text.clone(), Some(c.id.clone())));
    assert!(near([now.x, now.y], [before.x, before.y], 1.0), "it stays where it was");
    assert!((c.width - before.width - 10.0).abs() <= 1.0 && (c.height - before.height - 10.0).abs() <= 1.0);
    assert_eq!(ed.index(&c.id).unwrap() + 1, ed.index(&t).unwrap());
    // the arrow is at the box
    assert_eq!(bound(&ed), Some(c.id.clone()));
    assert!(ed.get(&c.id).unwrap().bound_elements.iter().flatten().any(|b| b.id == arrow));
    assert!(ed.get(&t).unwrap().bound_elements.is_none());

    ed.unbind_texts();
    let free = ed.get(&t).unwrap().clone();
    assert!(near([free.x, free.y], [now.x, now.y], 0.01) && free.text == now.text && free.angle == 0.4);
    assert_eq!((free.container_id.clone(), free.auto_resize), (None, Some(false)));
    assert_eq!(ed.selected, ids(&[&t, &c.id]));
    assert!(ed.labelled().is_empty());
}

#[test]
fn a_text_is_put_in_the_selected_shape() {
    let words = "a text that is longer than the box it goes in";
    for kind in [Kind::Rectangle, Kind::Ellipse, Kind::Diamond, Kind::StickyNote] {
        let mut ed = Editor::default();
        let t = add_text(&mut ed, words, 400.0, 0.0);
        let c = add_shape(&mut ed, kind.clone(), 0.0, 0.0, 120.0, 30.0);
        let over = add_shape(&mut ed, Kind::Rectangle, 900.0, 0.0, 10.0, 10.0);
        ed.selected = ids(&[&t, &c]);
        assert_eq!(ed.text_and_shape(), Some((t.clone(), c.clone())));
        assert!(ed.free_texts().is_empty(), "the shape is the one to put it in");
        ed.bind_text();
        assert_eq!(ed.selected, ids(&[&c]));
        assert_eq!(ed.elements().iter().map(|e| &e.id).collect::<Vec<_>>(), [&c, &t, &over]);
        let (shape, text) = (ed.get(&c).unwrap().clone(), ed.get(&t).unwrap().clone());
        assert!(shape.height > 30.0 && text.shown_text().contains('\n'), "{kind:?}");
        assert!(near(shape::center(&shape), shape::center(&text), 12.0), "{kind:?}");
        // and out again: the shape is as high as before
        ed.unbind_texts();
        let text = ed.get(&t).unwrap();
        assert!(text.container_id.is_none() && text.shown_text().contains('\n') && text.source_text() == words);
        if kind != Kind::StickyNote {
            assert_eq!(ed.get(&c).unwrap().height, 30.0, "{kind:?}");
        }
        // as wide as its words again
        ed.auto_size(&t);
        assert_eq!(ed.get(&t).unwrap().shown_text(), words);
    }
    // an arrow has its text half way
    let mut ed = Editor::default();
    let t = add_text(&mut ed, "yes", 400.0, 300.0);
    let arrow = add_arrow(&mut ed, [0.0, 0.0], [200.0, 0.0]);
    ed.selected = ids(&[&t, &arrow]);
    ed.bind_text();
    assert!(near(shape::center(ed.get(&t).unwrap()), [100.0, 0.0], 1.0));
    // a shape that has a text takes no other
    let other = add_text(&mut ed, "no", 0.0, 300.0);
    ed.selected = ids(&[&other, &arrow]);
    assert_eq!((ed.text_and_shape(), ed.free_texts()), (None, vec![other]));
}

#[test]
fn unused_files_are_pruned_after_history_drops_them() {
    let mut ed = Editor::default();
    let file = FileData::from_bytes("image/png", &[1, 2, 3]);
    let fid = file.id.clone();
    ed.add_image(file, (40.0, 20.0), [0.0, 0.0], 200.0);
    ed.commit();
    assert!(ed.scene.files.contains_key(&fid));

    // Deleting keeps the file while undo can still restore it.
    ed.delete_selected();
    ed.commit();
    assert!(ed.scene.elements.is_empty());
    assert!(ed.scene.files.contains_key(&fid));

    // Undo restores the image element and keeps its payload intact.
    ed.undo();
    assert_eq!(ed.scene.elements.len(), 1);
    assert!(ed.scene.files.contains_key(&fid));

    // Redo back past the image? Undo to before it was added, then make a new edit to drop redo.
    ed.undo();
    assert!(ed.scene.elements.is_empty());
    assert!(ed.scene.files.contains_key(&fid));
    add_shape(&mut ed, Kind::Rectangle, 0.0, 0.0, 50.0, 50.0);
    ed.commit();
    assert!(!ed.scene.files.contains_key(&fid));
}

/// Steps that fall off the end of the history take their images with them, but only those that
/// no other step has.
#[test]
fn files_go_with_the_oldest_steps() {
    let mut ed = Editor::default();
    let add = |ed: &mut Editor| {
        let file = FileData::from_bytes("image/png", &[1, 2, 3]);
        let id = file.id.clone();
        ed.add_image(file, (40.0, 20.0), [0.0, 0.0], 200.0);
        ed.commit();
        id
    };
    let (gone, back) = (add(&mut ed), add(&mut ed));
    let again = ed.elements().last().unwrap().clone();
    ed.select_all();
    ed.delete_selected();
    ed.commit();
    let shape = add_shape(&mut ed, Kind::Rectangle, 0.0, 0.0, 50.0, 50.0);
    ed.commit();
    let step = |ed: &mut Editor| {
        ed.edit(&shape, |e| e.x += 1.0);
        ed.commit();
    };
    (0..300).for_each(|_| step(&mut ed));
    // the second one is used once more in the middle
    ed.scene.elements.push(again.clone());
    ed.commit();
    ed.delete(&Ids::from([again.id.clone()]));
    ed.commit();
    assert!(ed.scene.files.contains_key(&gone) && ed.scene.files.contains_key(&back));
    (0..250).for_each(|_| step(&mut ed));
    assert!(!ed.scene.files.contains_key(&gone) && ed.scene.files.contains_key(&back));
    (0..300).for_each(|_| step(&mut ed));
    assert!(ed.scene.files.is_empty());
}

/// The box and the lasso, in both ways to select.
#[test]
fn what_a_box_and_a_lasso_select() {
    let mut ed = Editor::default();
    let shape = |ed: &mut Editor, kind: Kind, x: f64, group: Option<&str>| {
        let id = ed.add(Element { x, width: 100.0, height: 100.0, ..Element::new(kind) });
        ed.edit(&id, |e| e.group_ids = group.map(Into::into).into_iter().collect());
        id
    };
    let ids = |all: &[&String]| all.iter().map(|s| s.to_string()).collect::<Ids>();
    let a = shape(&mut ed, Kind::Rectangle, 0.0, None);
    let round = shape(&mut ed, Kind::Ellipse, 200.0, None);
    let (g1, g2) = (shape(&mut ed, Kind::Rectangle, 400.0, Some("g")), shape(&mut ed, Kind::Rectangle, 600.0, Some("g")));
    let b = |x1: f64, y1: f64, x2: f64, y2: f64| Bounds { x1, y1, x2, y2 };
    let around = |b: Bounds| b.corners().to_vec();
    // around one, and over a part of the next
    let r = b(-10.0, -10.0, 250.0, 110.0);
    assert_eq!(ed.boxed(r, false, false), ids(&[&a]));
    assert_eq!(ed.boxed(r, true, false), ids(&[&a, &round]));
    assert_eq!(ed.lassoed(&around(r), 1.0, false), ids(&[&a]));
    assert_eq!(ed.lassoed(&around(r), 1.0, true), ids(&[&a, &round]));
    // in the corner of an ellipse there's nothing of it, and inside of a shape no line
    for r in [b(195.0, -5.0, 210.0, 10.0), b(20.0, 20.0, 80.0, 80.0)] {
        assert!(ed.boxed(r, true, false).is_empty() && ed.lassoed(&around(r), 1.0, true).is_empty());
    }
    // a group goes together
    let r = b(390.0, -10.0, 510.0, 110.0);
    assert!(ed.boxed(r, false, false).is_empty() && ed.lassoed(&around(r), 1.0, false).is_empty());
    assert_eq!(ed.boxed(r, true, false), ids(&[&g1, &g2]));
    assert_eq!(ed.lassoed(&around(r), 1.0, true), ids(&[&g1, &g2]));
    assert_eq!(ed.boxed(b(390.0, -10.0, 710.0, 110.0), false, false), ids(&[&g1, &g2]));
    // locked ones never
    ed.edit(&a, |e| e.locked = true);
    assert!(ed.boxed(b(-10.0, -10.0, 110.0, 110.0), true, false).is_empty());
    // what a frame cuts off can't be touched
    let frame = shape(&mut ed, Kind::Frame, 1000.0, None);
    let half = shape(&mut ed, Kind::Rectangle, 1050.0, None);
    ed.edit(&half, |e| e.frame_id = Some(frame.clone()));
    assert!(ed.boxed(b(1120.0, -10.0, 1160.0, 110.0), true, false).is_empty());
    assert_eq!(ed.boxed(b(1040.0, 20.0, 1060.0, 40.0), true, false), ids(&[&half]));
}

/// Wherever the eraser crosses a line, from however far away and in steps of any length.
#[test]
fn what_the_eraser_crosses_is_touched() {
    for kind in [Kind::Rectangle, Kind::Diamond, Kind::Ellipse, Kind::Line, Kind::Arrow, Kind::Freedraw] {
        for angle in [0.0, 0.7] {
            let mut ed = Editor::default();
            let mut e = Element::new(kind.clone());
            (e.width, e.height, e.stroke_width, e.angle) = (300.0, 200.0, 1.0, angle);
            if e.has_points() {
                e.points = vec![[0.0, 0.0], [300.0, 200.0]];
            }
            ed.add(e);
            for step in [2.0, 7.3, 61.0, 900.0] {
                for px in [0.3, 1.0, 10.0] {
                    for i in 0..60 {
                        let x = 110.0 + 1.31 * i as f64;
                        let mut y = -300.0;
                        let mut touched = false;
                        while y < 500.0 {
                            touched |= !ed.touched([x, y], [x + 0.1, y + step], px).is_empty();
                            y += step;
                        }
                        assert!(touched, "{kind:?} turned by {angle}, steps of {step}, at {x}");
                    }
                }
            }
            // but not from beside it
            assert!(ed.touched([-60.0, -300.0], [-60.0, 500.0], 1.0).is_empty(), "{kind:?}");
        }
    }
}
