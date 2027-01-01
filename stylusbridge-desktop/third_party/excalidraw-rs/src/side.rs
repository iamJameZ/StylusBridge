//! The panel with the library or the slides. It's at the right, or at the left if the toolbar is at
//! the right. Pinned, it stays there. Else it lies over the canvas and what's beside it, until
//! there's a click somewhere else.

use crate::app::{App, Toolbar};
use crate::icons;
use crate::keys::Action;
use crate::lang::t;
use crate::ui::icon_button;
use egui::{Color32, Context, Order, PointerButton, Sense, Ui, vec2};

/// How wide it is.
pub const PANEL: f32 = 264.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Library,
    Slides,
    Find,
}

impl App {
    /// Which one is on the screen.
    pub fn shown_side(&self) -> Option<Side> {
        let open = match () {
            _ if self.library.open => Some(Side::Library),
            _ if self.slides.open => Some(Side::Slides),
            _ => self.find.open.then_some(Side::Find),
        };
        open.filter(|_| !self.prefs.zen && !self.view)
    }

    /// Whether it's there until there's a click somewhere else.
    pub fn side_is_loose(&self) -> bool {
        self.shown_side().is_some() && !self.prefs.side_pinned
    }

    pub fn open_side(&mut self, side: Option<Side>) {
        if let Some(s) = side.filter(|s| *s != Side::Find) {
            self.last_side = s;
        }
        self.library.open = side == Some(Side::Library);
        self.slides.open = side == Some(Side::Slides);
        self.find.open = side == Some(Side::Find);
        self.library.stop_naming();
        self.slides.stop_naming();
    }

    /// Closes it, or opens the one that was open last.
    pub fn toggle_side(&mut self) {
        match self.last_side {
            _ if self.shown_side().is_some() => self.open_side(None),
            Side::Slides => self.toggle_slides(),
            _ => self.toggle_library(),
        }
    }

    /// Closes it if it isn't pinned and there was a click outside of it. What belongs to it, like
    /// its menus, is above the other panels.
    pub fn close_loose_side(&mut self, ctx: &Context) {
        let elsewhere = self.dialog.is_some() || self.is_asking() || egui::Popup::is_any_open(ctx);
        if !self.side_is_loose() || elsewhere || self.library.occupied() || self.slides.busy() {
            return;
        }
        let panel = self.side_rect;
        let pressed = ctx.input(|i| {
            let mut all = i.events.iter().filter_map(|e| match e {
                egui::Event::PointerButton { pos, pressed: true, button, .. } => Some((*pos, *button)),
                _ => None,
            });
            all.find(|(p, b)| !panel.contains(*p) && !(*b == PointerButton::Primary && self.side_button.contains(*p)))
        });
        // the window can be moved meanwhile
        let below = |l: egui::LayerId| matches!(l.order, Order::Background | Order::Middle);
        if pressed.is_some_and(|(p, _)| ctx.layer_id_at(p).is_none_or(below)) {
            self.open_side(None);
        }
    }

    /// Whether it's at the left: away from the toolbar.
    pub fn side_at_left(&self) -> bool {
        self.prefs.toolbar == Toolbar::Right
    }

    pub fn side_panel(&mut self, ui: &mut Ui, side: Side) {
        let (r, at_left) = (self.side_rect, self.side_at_left());
        ui.set_width(r.width());
        ui.set_height(r.height());
        // or clicks would go to the canvas
        ui.interact(r, ui.scope_id().with("panel"), Sense::click_and_drag());
        if !self.prefs.side_pinned {
            let shadow = egui::Shadow { offset: [if at_left { 2 } else { -2 }, 0], blur: 16, spread: 0, color: Color32::from_black_alpha(40) };
            ui.painter().add(shadow.as_shape(r, 0.0));
        }
        ui.painter().rect_filled(r, 0.0, ui.visuals().panel_fill);
        ui.painter().vline(if at_left { r.right() } else { r.left() }, r.y_range(), ui.visuals().window_stroke);
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(12.0, 10.0))));
        let ui = &mut inner;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let all = [
                (Side::Library, icons::LIBRARY, Action::Library),
                (Side::Slides, icons::SLIDES, Action::Slides),
                (Side::Find, icons::SEARCH, Action::Find),
            ];
            for (s, icon, a) in all {
                if icon_button(ui, icon, a.name(), s == side, true, 28.0, "").clicked() && s != side {
                    if s == Side::Find { self.open_find() } else { self.open_side(Some(s)) }
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(ui, icons::CLOSE, t("buttons.close", "Close"), false, true, 28.0, "").clicked() {
                    self.open_side(None);
                }
                let pinned = self.prefs.side_pinned;
                if icon_button(ui, icons::PIN, t("labels.sidebarLock", "Keep sidebar open"), pinned, true, 28.0, "").clicked() {
                    self.prefs.side_pinned = !pinned;
                    self.save_preferences();
                }
            });
        });
        ui.add_space(6.0);
        match side {
            Side::Library => ui.push_id("library", |ui| self.library_panel(ui)),
            Side::Slides => ui.push_id("slides", |ui| self.slides_panel(ui)),
            Side::Find => ui.push_id("find", |ui| self.find_panel(ui)),
        };
    }
}
