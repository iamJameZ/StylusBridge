//! The window that makes a chart without a table to paste: first its kind, then its numbers.

use crate::app::{App, Dialog};
use crate::chart::{Chart, Table, cells, number};
use crate::icons;
use crate::lang::{fill, plain, t, visual};
use crate::ui::{BAD, BAD_IN_DARK, accent, icon_button, paragraph};
use egui::{Align, Align2, Color32, FontId, Id, Key, Layout, Modifiers, Rect, RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};

/// Without the one with the names.
pub const ROWS: usize = 50;
/// Of numbers. There are as many colours.
pub const COLUMNS: usize = 10;
const CELL: egui::Vec2 = vec2(92.0, 30.0);
/// Beside and above the cells, for the crosses.
const EDGE: f32 = 20.0;

type Texture = Option<egui::TextureHandle>;

/// It's kept while the app is open, to change a number and add another chart.
#[derive(Default)]
pub struct ChartWindow {
    /// The second step.
    filling: bool,
    kind: Chart,
    start: usize,
    /// The first row has the names of the columns, the first column those of the rows.
    cells: Vec<Vec<String>>,
    /// The cell to go to.
    go: Option<(usize, usize)>,
    /// A cell was just entered: what's typed replaces all of it.
    entered: bool,
    /// What the pictures show, and the pictures.
    examples: Option<(String, Vec<Texture>)>,
    picture: Option<(String, Texture)>,
}

fn example() -> Vec<Vec<String>> {
    let row = |name: &str, tea: &str, coffee: &str| vec![name.to_string(), tea.into(), coffee.into()];
    vec![
        row(plain("app.chart_month", "Month"), plain("app.chart_tea", "Tea"), plain("app.chart_coffee", "Coffee")),
        row(plain("app.chart_jan", "Jan"), "10", "30"),
        row(plain("app.chart_feb", "Feb"), "20", "25"),
        row(plain("app.chart_march", "March"), "35", "5"),
    ]
}

/// As big as the example.
fn blank() -> Vec<Vec<String>> {
    vec![vec![String::new(); 3]; 4]
}

/// Empty rows and columns don't count.
fn used(all: &[Vec<String>]) -> (Vec<usize>, Vec<usize>) {
    let some = |s: &String| !s.trim().is_empty();
    let rows = (1..all.len()).filter(|r| all[*r].iter().any(some)).collect();
    let columns = (1..all.first().map_or(0, Vec::len)).filter(|c| all.iter().any(|r| some(&r[*c]))).collect();
    (rows, columns)
}

fn value(s: &str) -> Option<f64> {
    number(s.trim()).filter(|n| n.is_finite())
}

/// The table, if every number is one.
fn table_of(all: &[Vec<String>]) -> Option<Table> {
    let (rows, columns) = used(all);
    let named = |s: &str| Some(s.trim().to_string()).filter(|s| !s.is_empty());
    let mut series = vec![];
    for c in &columns {
        series.push((named(&all[0][*c]), rows.iter().map(|r| value(&all[*r][*c])).collect::<Option<Vec<f64>>>()?));
    }
    let title = if series.len() == 1 { series[0].0.clone() } else { all.first().and_then(|r| named(&r[0])) };
    let labels: Vec<String> = rows.iter().map(|r| all[*r][0].trim().to_string()).collect();
    let some = !rows.is_empty() && !columns.is_empty();
    some.then(|| Table::new(title, labels.iter().any(|l| !l.is_empty()).then_some(labels), series))
}

/// Puts cells in the table from one on, and makes it as big as needed. A table with words in it replaces everything.
/// In an empty table, numbers don't take the place of the names above them.
/// Returns whether some didn't fit.
fn put(all: &mut Vec<Vec<String>>, new: Vec<Vec<String>>, at: (usize, usize)) -> bool {
    let wide = new.iter().map(Vec::len).max().unwrap_or(0);
    let words = new.iter().flatten().any(|c| !c.is_empty() && value(c).is_none());
    let (mut row, mut column) = at;
    let empty = all.iter().flatten().all(|c| c.trim().is_empty());
    if empty && new.len() > 1 && wide == 1 && new[1..].iter().flatten().all(|c| value(c).is_some()) {
        (row, column) = (usize::from(value(&new[0][0]).is_some()), 1);
    }
    if (words || empty) && new.len() > 1 && wide > 1 {
        let names = new[0][0].is_empty() || new[0][1..].iter().all(|c| value(c).is_none());
        *all = vec![vec![String::new(); 2]; 2];
        (row, column) = (usize::from(!names), 0);
    }
    let mut left_out = false;
    for (i, line) in new.into_iter().enumerate() {
        for (k, s) in line.into_iter().enumerate() {
            let (r, c) = (row + i, column + k);
            if r > ROWS || c > COLUMNS {
                left_out |= !s.is_empty();
                continue;
            }
            let width = all[0].len().max(c + 1);
            all.resize(all.len().max(r + 1), vec![]);
            all.iter_mut().for_each(|l| l.resize(width, String::new()));
            all[r][c] = s;
        }
    }
    left_out
}

/// What was copied from a spreadsheet has tabs.
fn pasted(s: &str) -> Vec<Vec<String>> {
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    if s.contains('\t') {
        return cells(&s, '\t');
    }
    let even = |r: &Vec<Vec<String>>| r.len() > 1 && r[0].len() > 1 && r.iter().all(|l| l.len() == r[0].len());
    [',', ';'].map(|c| cells(&s, c)).into_iter().find(even).unwrap_or_else(|| cells(&s, '\t'))
}

fn cell_id(r: usize, c: usize) -> Id {
    Id::unique(("chart cell", r, c))
}

fn main_button(ui: &mut Ui, enabled: bool, name: &str) -> bool {
    let button = egui::Button::new(name).fill(ui.visuals().selection.bg_fill).min_size(vec2(96.0, 32.0));
    ui.add_enabled(enabled, button).clicked()
}

fn side_button(ui: &mut Ui, name: &str) -> bool {
    ui.add(egui::Button::new(name).min_size(vec2(0.0, 32.0))).clicked()
}

/// A line of the window with something at its end.
fn title(ui: &mut Ui, name: &str) -> bool {
    ui.horizontal(|ui| {
        ui.heading(name);
        let end = |ui: &mut Ui| icon_button(ui, icons::CLOSE, t("buttons.close", "Close"), false, true, 28.0, "").clicked();
        ui.with_layout(Layout::right_to_left(Align::Center), end).inner
    })
    .inner
}

fn show_picture(ui: &Ui, picture: &Texture, center: egui::Pos2, tint: Color32) {
    if let Some(p) = picture {
        let at = Rect::from_center_size(center, p.resolution_vec2() / ui.ctx().pixels_per_point());
        ui.painter().image(p.id(), at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
    }
}

impl App {
    pub fn open_charts(&mut self) {
        self.canvas.finish(&mut self.ed);
        self.ed.commit();
        self.charts.filling = false;
        self.dialog = Some(Dialog::InsertChart);
    }

    /// Returns whether it stays open.
    pub fn charts_window(&mut self, ui: &mut Ui) -> bool {
        let mut w = std::mem::take(&mut self.charts);
        let stays = if w.filling { self.fill_table(ui, &mut w) } else { self.choose_chart(ui, &mut w) };
        self.charts = w;
        stays
    }

    fn choose_chart(&mut self, ui: &mut Ui, w: &mut ChartWindow) -> bool {
        const GAP: f32 = 12.0;
        let screen = ui.ctx().content_rect().size();
        let wide = (screen.x - 60.0).min(600.0);
        ui.set_width(wide);
        if title(ui, t("app.chart_title", "Insert chart")) {
            return false;
        }
        let card = vec2((wide - GAP * 2.0) / 3.0, (screen.y - 300.0).clamp(90.0, 180.0));
        let words = example();
        let key = format!("{} {card:?} {} {words:?}", self.prefs.dark, ui.ctx().pixels_per_point());
        if w.examples.as_ref().is_none_or(|e| e.0 != key) {
            let table = table_of(&words).expect("it's complete");
            let one = |c| self.chart_picture(ui, table.draw(c, 0), card - vec2(24.0, 44.0));
            w.examples = Some((key, Chart::ALL.map(one).into()));
        }
        let mut next = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for (i, kind) in Chart::ALL.into_iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(card, Sense::click());
                let on = w.kind == kind;
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, kind.name()));
                let v = ui.visuals();
                let marked = on || resp.hovered() || resp.has_focus();
                let edge = if marked { accent(v.dark_mode) } else { v.window_stroke.color };
                let fill = if on { v.selection.bg_fill.gamma_multiply(0.4) } else { v.extreme_bg_color };
                ui.painter().rect(r, 8.0, fill, Stroke::new(if on { 2.0 } else { 1.0 }, edge), StrokeKind::Inside);
                if let Some((_, all)) = &w.examples {
                    show_picture(ui, &all[i], r.center() - vec2(0.0, 11.0), Color32::WHITE);
                }
                let at = pos2(r.center().x, r.bottom() - 16.0);
                ui.painter().text(at, Align2::CENTER_CENTER, kind.name(), FontId::proportional(13.0), v.text_color());
                if resp.clicked() {
                    w.kind = kind;
                }
                next |= resp.double_clicked();
            }
        });
        ui.label(t("app.chart_example", "Example of the table"));
        ui.horizontal_top(|ui| {
            const SIZE: egui::Vec2 = vec2(94.0, 26.0);
            let (area, _) = ui.allocate_exact_size(vec2(SIZE.x * 3.0, SIZE.y * 4.0), Sense::hover());
            let v = ui.visuals().clone();
            for (i, s) in words.iter().flatten().enumerate() {
                let at = area.min + vec2((i % 3) as f32, (i / 3) as f32) * SIZE;
                let r = Rect::from_min_size(at, SIZE);
                let fill = if i < 3 { v.widgets.inactive.bg_fill } else { v.extreme_bg_color };
                ui.painter().rect(r, 0.0, fill, v.window_stroke, StrokeKind::Middle);
                ui.painter().text(r.center(), Align2::CENTER_CENTER, visual(s), FontId::proportional(12.0), v.text_color());
            }
            ui.add_space(8.0);
            let blue = accent(v.dark_mode).gamma_multiply(0.12);
            egui::Frame::new().fill(blue).corner_radius(8.0).inner_margin(12.0).show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(wide - area.width() - 16.0 - 24.0);
                    let en = "Next you fill in a table like this one. You can also copy cells from Excel or Google Sheets and paste them directly in the app.";
                    paragraph(ui, "app.chart_note", en);
                });
            });
        });
        ui.horizontal(|ui| {
            let limits = t("app.chart_limits", "2 to 50 rows (radar: at least 3), up to 10 columns of numbers");
            ui.label(RichText::new(limits).size(12.0).weak());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| next |= main_button(ui, true, t("app.chart_next", "Next")));
        });
        if next {
            w.filling = true;
            w.go = Some((0, 0));
            if w.cells.is_empty() {
                w.cells = blank();
            }
        }
        true
    }

    fn fill_table(&mut self, ui: &mut Ui, w: &mut ChartWindow) -> bool {
        let screen = ui.ctx().content_rect().size();
        let size = vec2((screen.x - 60.0).min(800.0), (screen.y - 60.0).min(430.0));
        let (all, _) = ui.allocate_exact_size(size, Sense::hover());
        let mut stays = true;
        ui.scope_builder(UiBuilder::new().max_rect(all.with_max_y(all.top() + 32.0)), |ui| stays = !title(ui, w.kind.name()));
        let body = Rect::from_min_max(all.min + vec2(0.0, 42.0), all.max - vec2(0.0, 44.0));
        let beside = if size.x > 700.0 { 300.0 } else { 220.0 };
        let left = body.with_max_x(body.right() - beside - 16.0);
        let right = body.with_min_x(body.right() - beside);

        self.table_keys(ui, w);
        ui.scope_builder(UiBuilder::new().max_rect(left), |ui| {
            egui::ScrollArea::both().id_salt("chart table").max_height(left.height() - 46.0).show(ui, |ui| table_cells(ui, w));
            ui.spacing_mut().item_spacing.y = 4.0;
            let small = |s: &str| RichText::new(s).size(12.0).weak();
            ui.label(small(&crate::lang::keys(t("app.chart_paste", "Paste cells from Excel or Google Sheets with Ctrl+V"))));
            let (rows, columns) = ((w.cells.len() - 1).to_string(), (w.cells[0].len() - 1).to_string());
            let values = [("rows", &*rows), ("columns", &*columns)];
            ui.label(small(&fill("app.chart_used", "{rows} of 50 rows, {columns} of 10 columns", &values)));
        });

        // the chart as it'll be
        let table = table_of(&w.cells);
        let ready = table.as_ref().is_some_and(|t| t.fits(w.kind));
        let r = right.with_max_y(right.top() + (right.height() - 44.0).min(beside * 0.86));
        if let Some(t) = table.as_ref().filter(|_| ready) {
            let key = format!("{} {:?} {} {r:?} {} {t:?}", self.prefs.dark, w.kind, w.start, ui.ctx().pixels_per_point());
            if w.picture.as_ref().is_none_or(|p| p.0 != key) {
                w.picture = Some((key, self.chart_picture(ui, t.draw(w.kind, w.start), r.size() - vec2(24.0, 24.0))));
            }
        } else if used(&w.cells).0.is_empty() {
            w.picture = None;
        }
        let v = ui.visuals();
        ui.painter().rect(r, 8.0, v.extreme_bg_color, v.window_stroke, StrokeKind::Inside);
        if let Some((_, p)) = &w.picture {
            // the last one that was right
            show_picture(ui, p, r.center(), if ready { Color32::WHITE } else { Color32::from_white_alpha(70) });
        }
        if !ready {
            let some = !used(&w.cells).0.is_empty() && !used(&w.cells).1.is_empty();
            let (problem, color) = match (&table, w.kind) {
                (None, _) if some => (t("app.chart_red", "The cells in red aren't numbers."), if v.dark_mode { BAD_IN_DARK } else { BAD }),
                (_, Chart::Radar) => (t("app.chart_few_radar", "A radar chart needs at least 3 rows."), v.weak_text_color()),
                _ => (t("app.chart_few", "A chart needs at least 2 rows."), v.weak_text_color()),
            };
            let below = right.with_min_y(r.bottom() + 8.0);
            ui.scope_builder(UiBuilder::new().max_rect(below), |ui| ui.label(RichText::new(problem).color(color)));
        }

        let buttons = all.with_min_y(all.bottom() - 34.0);
        let mut insert = false;
        ui.scope_builder(UiBuilder::new().max_rect(buttons).layout(Layout::left_to_right(Align::Center)), |ui| {
            if side_button(ui, t("app.chart_back", "Back")) {
                w.filling = false;
            }
            if side_button(ui, t("app.chart_clear", "Clear table")) {
                w.cells = blank();
                w.go = Some((0, 0));
            }
            if side_button(ui, t("app.other_colors", "Other colours")) {
                w.start = crate::chart::other_colors(w.start);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| insert = main_button(ui, ready, t("mermaid.button", "Insert")));
        });
        if let Some(t) = table.filter(|_| insert) {
            self.add_chart(&t, w.kind, w.start);
            return false;
        }
        stays
    }

    /// What's pasted, and going up and down, before a cell takes it.
    fn table_keys(&mut self, ui: &Ui, w: &mut ChartWindow) {
        let (rows, columns) = (w.cells.len(), w.cells[0].len());
        let focused = ui.memory(|m| m.focused());
        let at = (0..rows).flat_map(|r| (0..columns).map(move |c| (r, c))).find(|(r, c)| focused == Some(cell_id(*r, *c)));
        if let Some((r, c)) = at {
            let pressed = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
            let down = pressed(Key::Enter) | pressed(Key::ArrowDown);
            let up = pressed(Key::ArrowUp);
            if down && r + 1 < rows {
                w.go = Some((r + 1, c));
            } else if up && r > 0 {
                w.go = Some((r - 1, c));
            }
        }
        let text = ui.input_mut(|i| {
            let k = i.events.iter().position(|e| matches!(e, egui::Event::Paste(_)))?;
            if let egui::Event::Paste(s) = i.events.remove(k) { Some((k, s)) } else { None }
        });
        let Some((k, text)) = text else { return };
        let new = pasted(&text);
        match &new[..] {
            [] => {}
            // it goes where the cursor is
            [line] if line.len() == 1 => {
                let s = line[0].clone();
                ui.input_mut(|i| i.events.insert(k, egui::Event::Paste(s)));
            }
            _ => {
                if put(&mut w.cells, new, at.unwrap_or((1, 1))) {
                    self.say(ui.ctx(), t("app.chart_left_out", "Only 50 rows and 10 columns fit. The rest was left out."));
                }
                w.go = Some(at.unwrap_or((1, 1))).filter(|(r, c)| *r < w.cells.len() && *c < w.cells[0].len());
            }
        }
    }
}

fn table_cells(ui: &mut Ui, w: &mut ChartWindow) {
    ui.spacing_mut().item_spacing.y = 6.0;
    let (rows, columns) = (w.cells.len(), w.cells[0].len());
    let size = vec2(columns as f32, rows as f32) * CELL;
    let (area, _) = ui.allocate_exact_size(size + vec2(EDGE + 20.0, EDGE), Sense::hover());
    let grid = Rect::from_min_size(area.min + vec2(1.0, EDGE), size);
    let (used_rows, used_columns) = used(&w.cells);
    let v = ui.visuals().clone();
    let line = Stroke::new(1.0, v.window_stroke.color);
    let red = if v.dark_mode { BAD_IN_DARK } else { BAD };
    let mut marked = vec![];
    for r in 0..rows {
        for c in 0..columns {
            let cell = Rect::from_min_size(grid.min + vec2(c as f32, r as f32) * CELL, CELL);
            let id = cell_id(r, c);
            if w.go == Some((r, c)) {
                w.go = None;
                ui.memory_mut(|m| m.request_focus(id));
            }
            let fill = if r == 0 { v.widgets.inactive.bg_fill } else { v.extreme_bg_color };
            ui.painter().rect(cell, 0.0, fill, line, StrokeKind::Middle);
            let edit = egui::TextEdit::singleline(&mut w.cells[r][c])
                .id(id)
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::symmetric(6, 0))
                .min_size(CELL)
                .desired_width(CELL.x - 12.0)
                .align(Align2::CENTER_CENTER);
            let mut inside = ui.new_child(UiBuilder::new().max_rect(cell).layout(Layout::top_down(Align::Min)));
            let mut out = edit.show(&mut inside);
            if out.response.gained_focus() {
                w.entered = true;
                out.response.scroll_to_me(None);
            }
            if out.response.has_focus() {
                // a press would put the cursor somewhere again
                if w.entered && !ui.input(|i| i.pointer.any_down()) {
                    w.entered = false;
                    let end = w.cells[r][c].chars().count();
                    let range = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(end));
                    out.state.cursor.set_char_range(Some(range));
                    out.state.store(ui.ctx(), id);
                    ui.ctx().request_repaint();
                }
                marked.push((cell, accent(v.dark_mode)));
            }
            let number = r > 0 && c > 0 && used_rows.contains(&r) && used_columns.contains(&c);
            if number && value(&w.cells[r][c]).is_none() {
                marked.push((cell, red));
            }
        }
    }
    // above the lines of the others
    for (cell, color) in marked {
        ui.painter().rect_stroke(cell, 0.0, Stroke::new(1.5, color), StrokeKind::Middle);
    }

    let square = |center| Rect::from_center_size(center, vec2(18.0, 18.0));
    let cross = |ui: &Ui, center, id: &str, name: &str| {
        let r = square(center);
        let resp = ui.interact(r, Id::unique(id), Sense::CLICK).on_hover_text(name);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
        if resp.hovered() {
            ui.painter().rect_filled(r, 4.0, v.widgets.hovered.bg_fill);
        }
        icons::paint(ui.painter(), r.shrink(2.0), icons::CLOSE, red, 1.4);
        resp.clicked()
    };
    let mouse = ui.input(|i| i.pointer.hover_pos()).filter(|p| area.contains(*p) && ui.clip_rect().contains(*p));
    if let Some(p) = mouse {
        let r = ((p.y - grid.top()) / CELL.y).floor();
        let c = ((p.x - grid.left()) / CELL.x).floor();
        if r >= 1.0 && (r as usize) < rows && rows > 2 {
            let at = pos2(grid.right() + 12.0, grid.top() + (r + 0.5) * CELL.y);
            if cross(ui, at, "remove row", t("app.chart_remove_row", "Remove this row")) {
                w.cells.remove(r as usize);
            }
        }
        if c >= 1.0 && (c as usize) < columns && columns > 2 {
            let at = pos2(grid.left() + (c + 0.5) * CELL.x, grid.top() - 10.0);
            if cross(ui, at, "remove column", t("app.chart_remove_column", "Remove this column")) {
                w.cells.iter_mut().for_each(|l| drop(l.remove(c as usize)));
            }
        }
    }
    if columns <= COLUMNS {
        let r = Rect::from_center_size(pos2(grid.right() + 18.0, grid.top() + CELL.y / 2.0), vec2(26.0, 26.0));
        let name = t("app.chart_column", "Add a column");
        let resp = ui.interact(r, Id::unique("add column"), Sense::CLICK).on_hover_text(name);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
        let fill = if resp.hovered() { v.widgets.hovered.bg_fill } else { v.widgets.inactive.bg_fill };
        ui.painter().rect_filled(r, 6.0, fill);
        icons::paint(ui.painter(), r.shrink(5.0), icons::PLUS, v.text_color(), 1.4);
        if resp.clicked() {
            w.cells.iter_mut().for_each(|l| l.push(String::new()));
            w.go = Some((0, columns));
        }
    }
    ui.add_enabled_ui(rows <= ROWS, |ui| {
        if ui.button(format!("+ {}", t("app.chart_row", "Row"))).clicked() {
            w.cells.push(vec![String::new(); w.cells[0].len()]);
            w.go = Some((rows, 0));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(s: &str) -> Vec<Vec<String>> {
        s.lines().map(|l| l.split('|').map(String::from).collect()).collect()
    }

    #[test]
    fn a_table_that_is_typed_is_as_one_that_is_pasted() {
        let t = table_of(&example()).unwrap();
        assert_eq!(t, crate::chart::table("Month\tTea\tCoffee\nJan\t10\t30\nFeb\t20\t25\nMarch\t35\t5").unwrap());
        // empty rows and columns don't count
        let more = grid("Month|Tea||Coffee|\nJan|10||30|\n||||\nFeb|20||25|\nMarch|35||5|");
        assert_eq!(table_of(&more).unwrap(), t);
        // one column has its name above the chart
        let t = table_of(&grid("Month|Tea\nJan|1\nFeb|2")).unwrap();
        assert_eq!(t, crate::chart::table("Month\tTea\nJan\t1\nFeb\t2").unwrap());
        for s in ["Month|Tea\nJan|ten\nFeb|2", "Month|Tea\nJan|\nFeb|2", "|\n|", "Month|Tea\n|"] {
            assert!(table_of(&grid(s)).is_none(), "{s}");
        }
        let few = table_of(&grid("|Tea\nJan|1\nFeb|2")).unwrap();
        assert!(few.fits(Chart::Bars) && !few.fits(Chart::Radar));
        assert!(!table_of(&grid("|Tea\nJan|1")).unwrap().fits(Chart::Bars));
    }

    #[test]
    fn pasted_cells_find_their_place() {
        // a whole table replaces it
        let mut all = example();
        assert!(!put(&mut all, pasted("City\t2024\r\nParis\t1\r\n"), (2, 2)));
        assert_eq!(all, grid("|\nCity|2024\nParis|1"));
        put(&mut all, pasted("\t2024\t2025\r\nParis\t1\t2\r\n"), (0, 0));
        assert_eq!(all, grid("|2024|2025\nParis|1|2"));
        put(&mut all, pasted("Who,Tea\nAnna,1\nBen,2"), (0, 0));
        assert_eq!(all, grid("Who|Tea\nAnna|1\nBen|2"));
        // numbers go where the cursor is
        put(&mut all, pasted("7\t8\r\n9\t10\r\n"), (2, 1));
        assert_eq!(all, grid("Who|Tea|\nAnna|1|\nBen|7|8\n|9|10"));
        put(&mut all, pasted("3\n4"), (1, 1));
        assert_eq!(all[1][1..], ["3", ""]);
        assert_eq!(all[2][1..], ["4", "8"]);
        // in an empty one, below the names
        let mut all = blank();
        put(&mut all, pasted("2024\t5\r\n2025\t6\r\n"), (0, 0));
        assert_eq!(all, grid("|\n2024|5\n2025|6"));
        for (s, expected) in [("5\n6", "||\n|5|\n|6|\n||"), ("Tea\n5\n6", "|Tea|\n|5|\n|6|\n||"), ("Month\nJan\nFeb", "Month||\nJan||\nFeb||\n||")] {
            let mut all = blank();
            put(&mut all, pasted(s), (0, 0));
            assert_eq!(all, grid(expected), "{s}");
        }
        // as much as fits
        let line = |r: usize| (0..14).map(|c| if r == 0 || c == 0 { format!("n{c}") } else { "1".into() }).collect::<Vec<_>>().join("\t");
        let big = (0..70).map(line).collect::<Vec<_>>().join("\n");
        assert!(put(&mut all, pasted(&big), (0, 0)));
        assert_eq!((all.len(), all[0].len()), (ROWS + 1, COLUMNS + 1));
        assert!(all.iter().all(|l| l.len() == COLUMNS + 1) && table_of(&all).is_some());
    }
}
