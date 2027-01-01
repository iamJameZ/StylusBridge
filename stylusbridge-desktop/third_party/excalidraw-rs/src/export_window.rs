//! The window for exporting: what it'll look like at the left, and the choices at the right.

use crate::app::{App, Ask, Dialog, Format, Preview};
use crate::color;
use crate::export::{self, Paper};
use crate::icons;
use crate::lang::{fill, is_rtl, lines, plain, t};
use crate::model::Kind;
use crate::pptx::slide_size;
use crate::raster::{Context, drawn_bounds, render_scene};
use crate::ui::{accent, checkerboard, first_button, icon_button, island};
use egui::{Align, Align2, Color32, CornerRadius, FontId, Layout, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};

/// How wide the part with the choices is.
const CHOICES: f32 = 292.0;
const MARGIN: f32 = 16.0;

impl Format {
    const ALL: [Format; 4] = [Format::Png, Format::Svg, Format::Pdf, Format::PowerPoint];

    fn name(self) -> &'static str {
        ["PNG", "SVG", "PDF", "PowerPoint"][self as usize]
    }

    fn icon(self) -> &'static str {
        [icons::IMAGE, icons::VECTOR, icons::PDF, icons::PPT][self as usize]
    }

    fn ask(self) -> Ask {
        [Ask::ExportPng, Ask::ExportSvg, Ask::ExportPdf, Ask::ExportPptx][self as usize]
    }

    fn has_pages(self) -> bool {
        matches!(self, Format::Pdf | Format::PowerPoint)
    }
}

impl App {
    pub fn export_dialog(&mut self, ui: &mut Ui, dialog: &mut Dialog, keep: &mut bool) {
        let screen = ui.ctx().content_rect().size();
        let size = vec2((screen.x - 40.0).min(820.0), (screen.y - 40.0).min(500.0));
        let (all, _) = ui.allocate_exact_size(size, Sense::hover());
        let picture = all.with_max_x(all.right() - CHOICES);
        self.export_picture(ui, picture, dialog);
        let inner = all.with_min_x(picture.right()).shrink(MARGIN);
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| self.export_choices(ui, inner, dialog, keep));
    }

    /// What it'll look like, one page at a time.
    fn export_picture(&mut self, ui: &mut Ui, r: Rect, dialog: &mut Dialog) {
        let Dialog::Export { format, settings: s, selection, page, preview } = dialog else { return };
        let v = ui.visuals();
        let round = v.window_corner_radius;
        let gray = if v.dark_mode { Color32::from_gray(24) } else { Color32::from_rgb(0xf1, 0xf3, 0xf5) };
        let line = v.window_stroke;
        ui.painter().rect_filled(r, CornerRadius { ne: 0, se: 0, ..round }, gray);
        ui.painter().vline(r.right(), r.y_range(), line);
        let room = Rect::from_min_max(r.min + vec2(MARGIN, MARGIN), r.max - vec2(MARGIN, 60.0));

        let paged = format.has_pages();
        let key = format!("{format:?} {} {} {selection} {} {} {:?} {} {page}", s.background, s.dark, s.each_frame, self.front_tab(), s.paper, s.landscape);
        if preview.as_ref().is_none_or(|p| p.key != key) {
            let scene = self.scope_of(*selection);
            let cx = Context { dark: s.dark, canvas: scene.background(), files: &scene.files, images: &self.canvas.images };
            let (mut pages, mut shape) = (1, None);
            let (mut elements, mut bounds) = (scene.elements.clone(), drawn_bounds(&scene.elements, &cx).expand(s.padding));
            if paged && let Ok(mut all) = export::pages(&scene.elements, "", s, &cx) {
                pages = all.len();
                shape = (*format == Format::PowerPoint).then(|| slide_size(&all));
                let one = all.swap_remove((*page).min(pages - 1));
                shape = shape.or_else(|| s.page_size());
                (elements, bounds) = (one.elements, one.bounds);
            }
            let sharp = ui.ctx().pixels_per_point() as f64;
            let k = (room.width() as f64 * sharp / bounds.width()).min(room.height() as f64 * sharp / bounds.height()).min(2.0 * sharp);
            let paper = s.background.then(|| color::resolve(scene.background(), s.dark));
            let some = !scene.elements.is_empty();
            let texture = some.then(|| render_scene(&elements, bounds, k, paper, &cx)).flatten().map(|p| {
                let img = egui::ColorImage::from_rgba_premultiplied([p.width() as usize, p.height() as usize], p.data());
                ui.ctx().load_texture("preview", img, egui::TextureOptions::LINEAR)
            });
            let size = if some { [bounds.width(), bounds.height()] } else { [0.0, 0.0] };
            *preview = Some(Preview { key, texture, size, pages, shape, paper });
        }
        let shown = preview.as_ref().expect("just made");
        let Some(texture) = &shown.texture else {
            let empty = t("alerts.cannotExportEmptyCanvas", "The canvas is empty");
            ui.painter().text(r.center(), Align2::CENTER_CENTER, empty, FontId::proportional(14.0), Color32::GRAY);
            return;
        };
        let fit = |w: f32, h: f32, into: Rect, most: f32| {
            let k = (into.width() / w).min(into.height() / h).min(most);
            Rect::from_center_size(into.center(), vec2(w, h) * k)
        };
        let [w, h] = shown.size.map(|v| v as f32);
        let paper = shown.shape.map_or_else(|| fit(w, h, room, 2.0), |(pw, ph)| fit(pw as f32, ph as f32, room, f32::INFINITY));
        let at = fit(w, h, paper, f32::INFINITY);
        match shown.paper.filter(|c| c.3 > 0) {
            Some(c) => drop(ui.painter().rect_filled(paper, 0.0, Color32::from_rgba_unmultiplied(c.0, c.1, c.2, c.3))),
            // paper is white, and pictures are transparent
            None if paged => drop(ui.painter().rect_filled(paper, 0.0, Color32::WHITE)),
            None => checkerboard(ui.painter(), paper, ui.visuals().dark_mode),
        }
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ui.painter().image(texture.id(), at, uv, Color32::WHITE);
        ui.painter().rect_stroke(paper, 0.0, line, StrokeKind::Outside);

        let badge = Rect::from_center_size(pos2(r.center().x, r.bottom() - 30.0), vec2(220.0, 36.0));
        let pages = shown.pages;
        if !paged {
            let px = shown.size.map(|v| (v * s.scale).ceil() as u32);
            let text = format!("{} × {} px", px[0], px[1]);
            let text = ui.painter().layout_no_wrap(text, FontId::proportional(12.0), ui.visuals().text_color());
            let b = Rect::from_center_size(badge.center(), text.size() + vec2(24.0, 12.0));
            ui.painter().rect(b, 6.0, ui.visuals().panel_fill, line, StrokeKind::Inside);
            ui.painter().galley(b.center() - text.size() / 2.0, text, Color32::GRAY);
        } else if paged && pages > 1 {
            *page = (*page).min(pages - 1);
            let text = fill("app.page_of", "Page {number} of {count}", &[("number", &(*page + 1).to_string()), ("count", &pages.to_string())]);
            let wide = ui.painter().layout_no_wrap(text.clone(), FontId::proportional(12.0), Color32::GRAY).size().x;
            let b = Rect::from_center_size(badge.center(), vec2(wide + 84.0, 36.0));
            ui.scope_builder(UiBuilder::new().max_rect(b), |ui| {
                island(ui).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if icon_button(ui, icons::CHEVRON_BACK, t("app.page_before", "Previous page"), false, *page > 0, 26.0, "").clicked() {
                            *page -= 1;
                        }
                        ui.label(RichText::new(text).size(12.0));
                        if icon_button(ui, icons::CHEVRON, t("app.page_next", "Next page"), false, *page + 1 < pages, 26.0, "").clicked() {
                            *page += 1;
                        }
                    });
                });
            });
        }
    }

    fn export_choices(&mut self, ui: &mut Ui, r: Rect, dialog: &mut Dialog, keep: &mut bool) {
        let Dialog::Export { format, settings: s, selection, page, .. } = dialog else { return };
        ui.horizontal(|ui| {
            ui.heading(t("imageExportDialog.header", "Export"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, icons::CLOSE, t("buttons.close", "Close"), false, true, 28.0, "").clicked() {
                    *keep = false;
                }
            });
        });
        for two in Format::ALL.chunks(2) {
            ui.horizontal(|ui| {
                for f in two {
                    if format_button(ui, *f, f == format) {
                        (*format, *page) = (*f, 0);
                    }
                }
            });
        }
        let some = !self.ed.selected.is_empty();
        let scene = self.scope_of(*selection);
        let height = r.bottom() - 34.0 - 10.0 - ui.cursor().top();
        ui.scope(|ui| {
            egui::ScrollArea::vertical().id_salt(format.name()).max_height(height).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let frames = scene.elements.iter().any(|e| e.kind == Kind::Frame);
                match format {
                    Format::Png | Format::Svg => scales(ui, &mut s.scale),
                    Format::Pdf => {
                        toggle(ui, plain("app.pdf_frames", "One page per frame"), "", &mut s.each_frame, frames);
                        papers(ui, s);
                    }
                    Format::PowerPoint => {
                        toggle(ui, plain("app.pptx_frames", "One slide per frame"), "", &mut s.each_frame, frames);
                    }
                }
                toggle(ui, plain("imageExportDialog.label.withBackground", "Background"), "", &mut s.background, true);
                toggle(ui, plain("imageExportDialog.label.darkMode", "Dark mode"), "", &mut s.dark, true);
                if some {
                    toggle(ui, plain("imageExportDialog.label.onlySelected", "Only selected"), "", selection, true);
                }
                if *format == Format::PowerPoint {
                    let mut shapes = !s.pictures;
                    let about = plain("app.pptx_edit", "Edit the drawing in PowerPoint");
                    if toggle(ui, plain("app.pptx_shapes", "Editable shapes"), about, &mut shapes, true) {
                        s.pictures = !shapes;
                        self.prefs.slide_pictures = s.pictures;
                        self.save_preferences();
                    }
                } else if !format.has_pages() {
                    let about = plain("app.embed_about", "Open the file later to edit the drawing");
                    toggle(ui, plain("imageExportDialog.label.embedScene", "Include drawing data"), about, &mut s.drawing, true);
                }
            });
        });

        let row = r.with_min_y(r.bottom() - 34.0);
        let (format, s, selection, page) = (*format, *s, *selection, *page);
        ui.scope_builder(UiBuilder::new().max_rect(row).layout(Layout::left_to_right(Align::Min)), |ui| {
            ui.add_enabled_ui(!scene.elements.is_empty(), |ui| {
                let copies = !format.has_pages();
                let width = if copies { row.width() * 0.6 } else { row.width() };
                if first_button(ui, &fill("app.save_format", "Save {format}", &[("format", format.name())]), vec2(width, 34.0)).clicked() {
                    self.ask = Some(format.ask());
                }
                let copy = egui::Button::new(t("labels.copy", "Copy")).truncate();
                if copies && ui.add_sized(vec2(ui.available_width(), 34.0), copy).clicked() {
                    // stays open if that fails
                    self.dialog = Some(Dialog::Export { format, settings: s, selection, page, preview: None });
                    *keep = false;
                    let ctx = ui.ctx().clone();
                    if format == Format::Png { self.copy_png(&ctx) } else { self.copy_svg(&ctx) }
                }
            });
        });
    }
}

/// An icon and a name, together in the middle.
fn format_button(ui: &mut Ui, f: Format, on: bool) -> bool {
    let gap = ui.spacing().item_spacing.x;
    let (r, resp) = ui.allocate_exact_size(vec2((CHOICES - 2.0 * MARGIN - gap) / 2.0, 34.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(Role::Button, true, on, f.name()));
    let v = ui.visuals();
    let ink = accent(v.dark_mode);
    let fill = if on { v.widgets.active.bg_fill } else if resp.hovered() { v.widgets.inactive.bg_fill } else { Color32::TRANSPARENT };
    let edge = if on || resp.has_focus() { Stroke::new(1.0, ink) } else { v.window_stroke };
    let color = v.text_color();
    ui.painter().rect(r, 6.0, fill, edge, StrokeKind::Inside);
    let text = ui.painter().layout_no_wrap(f.name().into(), FontId::proportional(14.0), color);
    let left = r.center().x - (20.0 + 7.0 + text.size().x) / 2.0;
    icons::paint(ui.painter(), Rect::from_min_size(pos2(left, r.center().y - 10.0), vec2(20.0, 20.0)), f.icon(), color, 1.3);
    ui.painter().galley(pos2(left + 27.0, r.center().y - text.size().y / 2.0), text, color);
    resp.clicked()
}

/// A line with a name at the left and a switch at the right. Returns whether it was changed.
fn toggle(ui: &mut Ui, name: &str, about: &str, on: &mut bool, enabled: bool) -> bool {
    let width = ui.available_width();
    let room = width - 48.0;
    let v = ui.visuals();
    let dim = if enabled { 1.0 } else { 0.4 };
    let (ink, weak, dark) = (v.text_color().gamma_multiply(dim), v.weak_text_color(), v.dark_mode);
    let lay = |s: &str, size: f32, color: Color32| {
        let font = FontId::proportional(size);
        let fits = |l: &str| ui.painter().layout_no_wrap(l.into(), font.clone(), color).size().x <= room;
        let s = if is_rtl() { lines(s, fits) } else { s.into() };
        ui.painter().layout(s, font.clone(), color, room)
    };
    let size = egui::TextStyle::Body.resolve(ui.style()).size;
    let (name_text, about_text) = (lay(name, size, ink), lay(about, 12.0, weak));
    let more = if about.is_empty() { 0.0 } else { about_text.size().y + 2.0 };
    let first = name_text.size().y.max(20.0) + 8.0;
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (r, mut resp) = ui.allocate_exact_size(vec2(width, first + more), sense);
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    resp.widget_info(|| egui::WidgetInfo::selected(Role::CheckBox, enabled, *on, name));
    let line = Rect::from_min_size(r.min, vec2(width, first));
    let y = line.center().y - name_text.size().y / 2.0;
    let below = y + name_text.size().y;
    ui.painter().galley(pos2(r.left(), y), name_text, ink);
    if more > 0.0 {
        ui.painter().galley(pos2(r.left(), below + 1.0), about_text, weak);
    }
    let k = ui.ctx().animate_bool_responsive(resp.id, *on);
    let switch = Rect::from_center_size(pos2(line.right() - 20.0, line.center().y), vec2(36.0, 20.0));
    let off = Color32::from_gray(if dark { 90 } else { 173 });
    ui.painter().rect_filled(switch, 10.0, off.lerp_to_gamma(accent(dark), k).gamma_multiply(dim));
    let knob = if dark { Color32::from_gray(if *on { 18 } else { 220 }) } else { Color32::WHITE };
    ui.painter().circle_filled(pos2(egui::lerp(switch.left() + 10.0..=switch.right() - 10.0, k), switch.center().y), 7.5, knob);
    if resp.has_focus() {
        ui.painter().rect_stroke(switch.expand(2.0), 12.0, ui.visuals().selection.stroke, StrokeKind::Outside);
    }
    resp.changed()
}

/// How many pixels there are for each one of the drawing: also as many as this screen has.
fn scales(ui: &mut Ui, now: &mut f64) {
    let own = ui.ctx().input(|i| i.viewport().native_pixels_per_point).unwrap_or(1.0) as f64;
    let own = (own * 100.0).round() / 100.0;
    let mut all = vec![1.0, 2.0, 3.0];
    if !all.contains(&own) {
        all.push(own);
        all.sort_by(f64::total_cmp);
    }
    ui.horizontal(|ui| {
        ui.label(t("imageExportDialog.label.scale", "Scale"));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let en = "{{scale}}× matches this screen";
            let text = fill("imageExportDialog.label.scaleMatchesDisplay", en, &[("scale", &own.to_string())]);
            ui.add(egui::Label::new(RichText::new(text).size(11.0).weak()).truncate());
        });
    });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let width = (ui.available_width() - 4.0 * (all.len() - 1) as f32) / all.len() as f32;
        for v in &all {
            if one_of(ui, &format!("{v}×"), v == now, width) {
                *now = *v;
            }
        }
    });
    ui.add_space(4.0);
}

/// A button next to others, of which one is chosen. Returns whether it was clicked.
fn one_of(ui: &mut Ui, name: &str, on: bool, width: f32) -> bool {
    let edge = if on { Stroke::new(1.0, accent(ui.visuals().dark_mode)) } else { ui.visuals().window_stroke };
    let b = egui::Button::selectable(on, name).stroke(edge).frame_when_inactive(true).truncate();
    ui.add_sized(vec2(width, 28.0), b).clicked()
}

/// The size of the pages, and which way they're turned if they have one.
fn papers(ui: &mut Ui, s: &mut export::Settings) {
    let name = |p: Paper| match p {
        Paper::AsDrawn => t("app.page_as_drawn", "As drawn").to_string(),
        p => format!("{p:?}"),
    };
    ui.horizontal(|ui| {
        ui.label(t("app.page_size", "Page size"));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            egui::ComboBox::from_id_salt("paper").selected_text(name(s.paper)).width(130.0).show_ui(ui, |ui| {
                for p in Paper::ALL {
                    ui.selectable_value(&mut s.paper, p, name(p));
                }
            });
        });
    });
    if s.paper != Paper::AsDrawn {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let width = (ui.available_width() - 4.0) / 2.0;
            for (name, wide) in [(t("app.page_portrait", "Portrait"), false), (t("app.page_landscape", "Landscape"), true)] {
                if one_of(ui, name, s.landscape == wide, width) {
                    s.landscape = wide;
                }
            }
        });
        ui.add_space(4.0);
    }
}
