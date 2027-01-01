//! The list of fonts for texts: favourites, those that come with the program, and the computer's.

use crate::app::App;
use crate::fonts;
use crate::icons;
use crate::lang::{fill, t, visual};
use crate::text;
use crate::ui::{font_family, search_box, style_asked_for};
use egui::{Align, Align2, AtomExt as _, Color32, Context, FontId, Key, Popup, PopupCloseBehavior, Rect, RichText, Sense, Stroke, StrokeKind, TextureHandle, Ui, pos2, vec2};
use std::collections::{BTreeSet, HashMap};
use std::sync::mpsc::{Receiver, channel};

const WIDTH: f32 = 240.0;
/// How high a font is in the list.
const ROW: f32 = 28.0;
const SIZE: f32 = 15.0;

#[derive(Default)]
pub struct FontList {
    search: String,
    /// The computer's, once they've been looked for.
    installed: Option<Vec<(i64, String)>>,
    coming: Option<Receiver<Vec<(i64, String)>>>,
    /// Names drawn in their fonts, unless they can't be, by the pixels a point has as well.
    pictures: HashMap<(i64, u32), Option<TextureHandle>>,
    /// When it was last on the screen.
    shown: u64,
    /// Whether the font in use still has to be brought into view.
    find: bool,
    /// What the fonts were like when the shapes were drawn.
    changes: u64,
}

impl App {
    /// Drops the pictures of texts in fonts that have changed since, and of the list once it's closed.
    pub(crate) fn follow_fonts(&mut self, ctx: &Context) {
        let l = &mut self.font_list;
        if !l.pictures.is_empty() && ctx.cumulative_pass_nr() > l.shown + 2 {
            l.pictures.clear();
        }
        let now = fonts::changes();
        if std::mem::replace(&mut l.changes, now) != now {
            self.canvas.forget_shapes();
            self.library.forget_pictures();
            self.slides.forget_pictures();
        }
    }

    /// Says which fonts of the drawing this computer doesn't have.
    pub(crate) fn tell_missing_fonts(&mut self, ctx: &Context) {
        let used: BTreeSet<i64> = self.ed.elements().iter().filter(|e| e.is_text()).map(|e| e.font()).collect();
        let names: Vec<String> = used.into_iter().filter(|f| fonts::is_missing(*f)).filter_map(fonts::name).collect();
        if !names.is_empty() {
            // others can have many or long ones in their files
            let mut shown = names.iter().take(3).map(|n| n.chars().take(40).collect()).collect::<Vec<String>>().join(", ");
            if names.len() > 3 {
                shown.push('…');
            }
            let en = "This drawing uses fonts this computer doesn't have: {names}";
            self.say(ctx, fill("app.missing_fonts", en, &[("names", &shown)]));
            if let Some(toast) = &mut self.toast {
                toast.1 += 4.0;
            }
        }
    }

    /// The fonts to choose from. Gives the one that's chosen.
    pub(crate) fn font_choice(&mut self, ui: &mut Ui, now: i64) -> Option<i64> {
        let name = fonts::name(now).map_or_else(|| t("app.other", "Other").to_string(), |n| visual(&n));
        // down to the end of the window
        let height = (ui.ctx().content_rect().bottom() - ui.cursor().top() - 100.0).clamp(200.0, 540.0);
        // like egui's own, of which the list can't be this high
        let id = ui.make_persistent_id("fonts");
        if style_asked_for(ui, "font") {
            Popup::toggle_id(ui.ctx(), id);
        }
        let open = Popup::is_id_open(ui.ctx(), id);
        let arrow = |ui: &Ui, at: egui::AtomPaintArgs| {
            let r = Rect::from_center_size(at.rect.right_center() - vec2(6.0, 0.0), vec2(9.0, 6.0));
            let color = ui.visuals().widgets.inactive.fg_stroke.color;
            ui.painter().add(egui::Shape::convex_polygon(vec![r.left_top(), r.right_top(), r.center_bottom()], color, Stroke::NONE));
        };
        let arrow = egui::Atom::paint(vec2(12.0, 12.0), arrow).atom_grow(true).atom_align(Align2::RIGHT_CENTER);
        let button = ui.add(egui::Button::new((name.as_str(), arrow)).selected(open).truncate().min_size(vec2(170.0, 0.0)));
        button.widget_info(|| {
            let mut info = egui::WidgetInfo::new(egui::Role::ComboBox);
            info.current_text_value = Some(name.clone());
            info
        });
        let list = Popup::menu(&button).id(id).close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        let picked = list.show(|ui| self.fonts_to_choose(ui, now, height)).and_then(|r| r.inner);
        if fonts::is_missing(now) {
            button.on_hover_text(t("app.not_installed", "Not on this computer"));
        }
        picked
    }

    /// Looks for the computer's fonts aside, as there can be hundreds, and new ones since last time.
    fn look_for_fonts(&mut self, ctx: &Context) {
        let (send, receive) = channel();
        self.font_list.coming = Some(receive);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            fonts::look_again();
            let known = |n: String| Some((fonts::number(&fonts::family_of(&n).into())?, n));
            let _ = send.send(fonts::installed().into_iter().filter_map(known).collect());
            ctx.request_repaint();
        });
    }

    fn fonts_to_choose(&mut self, ui: &mut Ui, now: i64, height: f32) -> Option<i64> {
        ui.set_width(WIDTH);
        let pass = ui.ctx().cumulative_pass_nr();
        let opened = pass > self.font_list.shown + 2;
        self.font_list.shown = pass;
        if opened {
            self.font_list.search.clear();
            self.font_list.find = true;
            self.look_for_fonts(ui.ctx());
        }
        if let Some(found) = self.font_list.coming.as_ref().and_then(|c| c.try_recv().ok()) {
            self.font_list.installed = Some(found);
            self.font_list.coming = None;
        }
        let edit = search_box(ui, &mut self.font_list.search, t("app.search_fonts", "Search fonts"), WIDTH);
        // after a click on a star too, or typing would go to the tools
        if opened || ui.memory(|m| m.focused().is_none()) && !edit.lost_focus() {
            edit.request_focus();
        }
        let look = self.font_list.search.trim().to_lowercase();
        self.font_list.find &= look.is_empty();

        let installed = self.font_list.installed.take();
        let others = installed.as_deref().unwrap_or_default();
        let built_in = text::FONTS.map(|f| (f.0, f.1.to_string()));
        let starred: Vec<i64> = self.prefs.favorite_fonts.iter().filter_map(fonts::number).collect();
        let find = |id: &i64| built_in.iter().chain(others).find(|f| f.0 == *id);
        let wanted = |f: &&(i64, String)| f.1.to_lowercase().contains(&look);
        let rest = |f: &&(i64, String)| wanted(f) && !starred.contains(&f.0);
        let parts: [(&str, Vec<&(i64, String)>); 3] = [
            (t("fontList.favoriteFonts", "Favorites"), starred.iter().filter_map(find).filter(wanted).collect()),
            (t("app.built_in", "Built-in"), built_in.iter().filter(rest).collect()),
            (t("app.on_computer", "On this computer"), others.iter().filter(rest).collect()),
        ];
        let mut picked = None;
        if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !look.is_empty() {
            picked = parts.iter().flat_map(|p| &p.1).next().map(|f| f.0);
        }
        // what's looked for starts at the top
        let (r, _) = ui.allocate_exact_size(vec2(WIDTH, height), Sense::hover());
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(r));
        let ui = &mut ui;
        egui::ScrollArea::vertical().id_salt(&look).auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let mut first = true;
            for (i, (name, fonts)) in parts.iter().enumerate().filter(|(_, p)| !p.1.is_empty()) {
                if !std::mem::take(&mut first) {
                    ui.separator();
                }
                ui.label(RichText::new(*name).size(12.0).weak());
                for (font, name) in fonts {
                    picked = self.font_row(ui, *font, name, now, i == 0).or(picked);
                }
            }
            if installed.is_none() {
                ui.vertical_centered(|ui| ui.spinner());
            } else if first {
                ui.label(RichText::new(t("fontList.empty", "No fonts found")).weak());
            }
        });
        self.font_list.installed = installed;
        if picked.is_some() {
            ui.close();
        }
        picked
    }

    /// One font, with the star that makes it a favourite. Gives it if it's chosen.
    fn font_row(&mut self, ui: &mut Ui, font: i64, name: &str, now: i64, favorite: bool) -> Option<i64> {
        let (r, row) = ui.allocate_exact_size(vec2(ui.available_width() - 8.0, ROW), Sense::click());
        row.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, font == now, name));
        if font == now && std::mem::take(&mut self.font_list.find) {
            ui.scroll_to_rect(r, Some(Align::Center));
        }
        if row.gained_focus() {
            row.scroll_to_me(None);
        }
        if !ui.is_rect_visible(r) {
            return row.clicked().then_some(font);
        }
        let v = ui.style().interact_selectable(&row, font == now);
        if font == now || row.hovered() || row.has_focus() {
            ui.painter().rect(r, 5.0, v.weak_bg_fill, v.bg_stroke, StrokeKind::Inside);
        }
        let color = ui.visuals().text_color();
        let place = Rect::from_min_max(r.min + vec2(8.0, 0.0), r.max - vec2(30.0, 0.0));
        let p = ui.painter_at(place);
        let width = if font < fonts::FIRST {
            let font = FontId::new(SIZE, font_family(font));
            p.text(place.left_center(), Align2::LEFT_CENTER, name, font, color).width()
        } else if let Some(picture) = self.font_picture(ui.ctx(), font, name) {
            let size = picture.resolution_vec2() / ui.ctx().pixels_per_point();
            let at = Rect::from_min_size(pos2(place.left(), place.center().y - size.y / 2.0), size);
            p.image(picture.id(), at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), color);
            size.x
        } else {
            // it doesn't have the letters for its name
            p.text(place.left_center(), Align2::LEFT_CENTER, visual(name), FontId::proportional(SIZE), color).width()
        };

        let at = Rect::from_center_size(pos2(r.right() - 15.0, r.center().y), vec2(24.0, 24.0));
        let star = ui.interact(at, row.id.with("star"), Sense::click());
        let hint = match favorite {
            true => t("fontList.removeFromFavorites", "Remove favorite"),
            false => t("app.add_favorite", "Add to favorites"),
        };
        star.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, favorite, format!("{hint}: {name}")));
        let color = match favorite || star.hovered() || star.has_focus() {
            true => Color32::from_rgb(0xf5, 0x9f, 0x00),
            false => ui.visuals().weak_text_color(),
        };
        if favorite {
            icons::paint(ui.painter(), at.shrink(4.0), icons::STAR_FULL, color, 1.0);
        }
        icons::paint(ui.painter(), at.shrink(4.0), icons::STAR, color, 1.3);
        if star.on_hover_text(hint).clicked() {
            let v = fonts::value(font);
            self.prefs.favorite_fonts.retain(|f| *f != v);
            if !favorite {
                self.prefs.favorite_fonts.push(v);
            }
            self.save_preferences();
            return None;
        }
        let row = if width > place.width() { row.on_hover_text(visual(name)) } else { row };
        row.clicked().then_some(font)
    }

    /// The name of one of the computer's in its own letters, if it has them.
    fn font_picture(&mut self, ctx: &Context, font: i64, name: &str) -> Option<TextureHandle> {
        let size = SIZE * ctx.pixels_per_point();
        let make = || Some(ctx.load_texture(name, fonts::installed_picture(name, size)?, egui::TextureOptions::LINEAR));
        let key = (font, (size * 100.0) as u32);
        if self.font_list.pictures.len() >= crate::sheets::LISTED && !self.font_list.pictures.contains_key(&key) {
            self.font_list.pictures.clear();
        }
        self.font_list.pictures.entry(key).or_insert_with(make).clone()
    }
}
