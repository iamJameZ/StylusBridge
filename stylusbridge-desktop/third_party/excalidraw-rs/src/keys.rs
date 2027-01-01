//! The keyboard shortcuts. Each can be changed, and no two things ever share one.

use crate::app::Tool;
use crate::editor::{Align, Order};
use crate::lang::{plain, t};
use crate::ui::TOOLS;
use egui::{Key, Modifiers};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// What a shortcut does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Tool(Tool),
    KeepTool,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    Fit,
    FitSelection,
    Grid,
    Snap,
    /// Arrows attach to shapes.
    Binding,
    /// To the middles of their sides as well.
    Midpoints,
    /// Only the tools around the drawing.
    Zen,
    /// The drawing can only be looked at.
    View,
    Minimap,
    Dark,
    Present,
    /// The panel with the slides.
    Slides,
    /// The panel with things to draw with again.
    Library,
    Preferences,
    Shortcuts,
    New,
    Open,
    Save,
    SaveAs,
    Close,
    NextTab,
    PreviousTab,
    Export,
    Undo,
    Redo,
    SelectAll,
    ClearCanvas,
    CopyPng,
    CopySvg,
    CopyStyle,
    PasteStyle,
    Duplicate,
    Group,
    Ungroup,
    /// Adds a link to an element, or changes it.
    Link,
    /// Shows the points of a line or an arrow.
    EditLine,
    Order(Order),
    Align(Align),
    FlipX,
    FlipY,
    Lock,
    /// Finds texts on the canvas.
    Find,
    /// A colour from the canvas: for the stroke, or else the background.
    Pick(bool),
    /// Opens the colours: of the stroke, or else the background.
    Colors(bool),
    Fonts,
    /// By so many screens to the right and down.
    Page(i8, i8),
    /// The exact size and place.
    Numbers,
    /// Finds anything the app does.
    Palette,
    PastePlain,
    InsertChart,
    SmallerText,
    BiggerText,
    /// In a shape or a frame, or out of it.
    Wrap,
    AutoSize,
    /// Horizontally or not.
    Distribute(bool),
}

/// Where it is in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Tools,
    View,
    Editor,
}

pub struct Shortcut {
    pub action: Action,
    pub section: Section,
    /// What it's called in the settings file.
    id: &'static str,
    /// The original's text, and ours in English. Tools have theirs already.
    name: (&'static str, &'static str),
    /// As long as the user doesn't change them. Empty if it has none.
    keys: &'static str,
}

/// Everything that can have a shortcut, in the order it's listed.
pub const SHORTCUTS: [Shortcut; 90] = {
    const fn tool(tool: Tool, id: &'static str, keys: &'static str) -> Shortcut {
        Shortcut { action: Action::Tool(tool), section: Section::Tools, id, name: ("", ""), keys }
    }
    const fn view(action: Action, id: &'static str, key: &'static str, name: &'static str, keys: &'static str) -> Shortcut {
        Shortcut { action, section: Section::View, id, name: (key, name), keys }
    }
    const fn edit(action: Action, id: &'static str, key: &'static str, name: &'static str, keys: &'static str) -> Shortcut {
        Shortcut { action, section: Section::Editor, id, name: (key, name), keys }
    }
    use Action as A;
    [
        tool(Tool::Hand, "hand", "H"),
        tool(Tool::Select, "select", "V"),
        tool(Tool::Lasso, "lasso", ""),
        tool(Tool::Rectangle, "rectangle", "R"),
        tool(Tool::Diamond, "diamond", "D"),
        tool(Tool::Ellipse, "ellipse", "O"),
        tool(Tool::Arrow, "arrow", "A"),
        tool(Tool::Line, "line", "L"),
        tool(Tool::Draw, "draw", "P"),
        tool(Tool::Sketch, "draw_to_shape", "Shift+X"),
        tool(Tool::Text, "text", "T"),
        tool(Tool::Note, "note", "N"),
        tool(Tool::Image, "image", "9"),
        tool(Tool::Frame, "frame", "F"),
        tool(Tool::Embed, "embed", ""),
        tool(Tool::Fill, "fill", "B"),
        tool(Tool::Eraser, "eraser", "E"),
        tool(Tool::Laser, "laser", "K"),
        tool(Tool::Diagram, "text_to_diagram", "M"),
        Shortcut {
            action: A::KeepTool,
            section: Section::Tools,
            id: "keep_tool",
            name: ("toolBar.lock", "Keep selected tool active after drawing"),
            keys: "Q",
        },
        Shortcut {
            action: A::EditLine,
            section: Section::Tools,
            id: "edit_line",
            name: ("helpDialog.editLineArrowPoints", "Edit line/arrow points"),
            keys: "Ctrl+Enter",
        },
        Shortcut {
            action: A::InsertChart,
            section: Section::Tools,
            id: "insert_chart",
            name: ("app.insert_chart", "Insert chart..."),
            keys: "",
        },
        view(A::ZoomIn, "zoom_in", "buttons.zoomIn", "Zoom in", "Ctrl++"),
        view(A::ZoomOut, "zoom_out", "buttons.zoomOut", "Zoom out", "Ctrl+-"),
        view(A::ResetZoom, "reset_zoom", "buttons.resetZoom", "Reset zoom", "Ctrl+0"),
        view(A::Fit, "zoom_to_fit", "helpDialog.zoomToFit", "Zoom to fit all elements", "Shift+1"),
        view(A::FitSelection, "zoom_to_selection", "helpDialog.zoomToSelection", "Zoom to selection", "Shift+2"),
        view(A::Grid, "grid", "labels.toggleGrid", "Show or hide the grid", "Ctrl+'"),
        view(A::Snap, "snap_to_objects", "buttons.objectsSnapMode", "Snap to objects", "Alt+S"),
        view(A::Binding, "arrow_binding", "labels.arrowBinding", "Arrow binding", ""),
        view(A::Midpoints, "snap_to_midpoints", "labels.midpointSnapping", "Snap to midpoints", ""),
        view(A::Zen, "zen_mode", "buttons.zenMode", "Zen mode", "Alt+Z"),
        view(A::View, "view_mode", "labels.viewMode", "View mode", "Alt+R"),
        view(A::Minimap, "minimap", "labels.minimap", "Minimap", ""),
        view(A::Dark, "dark_mode", "labels.toggleTheme", "Toggle light/dark theme", "Alt+Shift+D"),
        view(A::Present, "present", "app.present", "Start presentation", "F5"),
        view(A::Slides, "slides", "app.slides", "Slides", "F4"),
        view(A::Library, "library", "toolBar.library", "Library", "F6"),
        view(A::Page(0, -1), "page_up", "app.page_up", "One screen up", "PageUp"),
        view(A::Page(0, 1), "page_down", "app.page_down", "One screen down", "PageDown"),
        view(A::Page(-1, 0), "page_left", "app.page_left", "One screen to the left", "Shift+PageUp"),
        view(A::Page(1, 0), "page_right", "app.page_right", "One screen to the right", "Shift+PageDown"),
        view(A::Numbers, "properties", "stats.fullTitle", "Canvas & Shape properties", "Alt+/"),
        view(A::Palette, "command_palette", "commandPalette.title", "Command palette", "Ctrl+/"),
        view(A::Find, "find", "search.title", "Find on canvas", "Ctrl+F"),
        view(A::Preferences, "preferences", "labels.preferences", "Preferences", "Ctrl+,"),
        view(A::Shortcuts, "shortcuts", "helpDialog.shortcuts", "Keyboard shortcuts", "?"),
        edit(A::New, "new", "app.new", "New", "Ctrl+N"),
        edit(A::Open, "open", "buttons.load", "Open", "Ctrl+O"),
        edit(A::Save, "save", "buttons.save", "Save", "Ctrl+S"),
        edit(A::SaveAs, "save_as", "buttons.saveAs", "Save as", "Ctrl+Shift+S"),
        edit(A::Close, "close", "buttons.close", "Close", "Ctrl+W"),
        edit(A::NextTab, "next_tab", "app.next_tab", "Next tab", "Ctrl+Tab"),
        edit(A::PreviousTab, "previous_tab", "app.previous_tab", "Previous tab", "Ctrl+Shift+Tab"),
        edit(A::Export, "export", "buttons.exportImage", "Export image...", "Ctrl+Shift+E"),
        edit(A::Undo, "undo", "buttons.undo", "Undo", "Ctrl+Z"),
        edit(A::Redo, "redo", "buttons.redo", "Redo", "Ctrl+Shift+Z"),
        edit(A::SelectAll, "select_all", "labels.selectAll", "Select all", "Ctrl+A"),
        edit(A::ClearCanvas, "clear_canvas", "labels.clearCanvas", "Clear canvas", "Ctrl+Delete"),
        edit(A::CopyPng, "copy_as_png", "labels.copyAsPng", "Copy to clipboard as PNG", "Alt+Shift+C"),
        edit(A::CopySvg, "copy_as_svg", "labels.copyAsSvg", "Copy to clipboard as SVG", ""),
        edit(A::CopyStyle, "copy_styles", "labels.copyStyles", "Copy styles", "Ctrl+Alt+C"),
        edit(A::PasteStyle, "paste_styles", "labels.pasteStyles", "Paste styles", "Ctrl+Alt+V"),
        edit(A::PastePlain, "paste_as_plaintext", "labels.pasteAsPlaintext", "Paste as plaintext", "Ctrl+Shift+V"),
        edit(A::Duplicate, "duplicate", "labels.duplicateSelection", "Duplicate", "Ctrl+D"),
        edit(A::Group, "group", "labels.group", "Group selection", "Ctrl+G"),
        edit(A::Ungroup, "ungroup", "labels.ungroup", "Ungroup selection", "Ctrl+Shift+G"),
        edit(A::Link, "link", "toolBar.link", "Add / Update link for a selected shape", "Ctrl+K"),
        edit(A::Order(Order::Back), "send_to_back", "labels.sendToBack", "Send to back", "Ctrl+Shift+["),
        edit(A::Order(Order::Backward), "send_backward", "labels.sendBackward", "Send backward", "Ctrl+["),
        edit(A::Order(Order::Forward), "bring_forward", "labels.bringForward", "Bring forward", "Ctrl+]"),
        edit(A::Order(Order::Front), "bring_to_front", "labels.bringToFront", "Bring to front", "Ctrl+Shift+]"),
        edit(A::Align(Align::Left), "align_left", "labels.alignLeft", "Align left", "Ctrl+Shift+Left"),
        edit(A::Align(Align::Right), "align_right", "labels.alignRight", "Align right", "Ctrl+Shift+Right"),
        edit(A::Align(Align::Top), "align_top", "labels.alignTop", "Align top", "Ctrl+Shift+Up"),
        edit(A::Align(Align::Bottom), "align_bottom", "labels.alignBottom", "Align bottom", "Ctrl+Shift+Down"),
        edit(A::FlipX, "flip_horizontal", "labels.flipHorizontal", "Flip horizontal", "Shift+H"),
        edit(A::FlipY, "flip_vertical", "labels.flipVertical", "Flip vertical", "Shift+V"),
        edit(A::Distribute(true), "distribute_horizontally", "labels.distributeHorizontally", "Distribute horizontally", "Alt+H"),
        edit(A::Distribute(false), "distribute_vertically", "labels.distributeVertically", "Distribute vertically", "Alt+V"),
        edit(A::Wrap, "wrap", "labels.toggleWrap", "Wrap or unwrap selection", "W"),
        edit(A::AutoSize, "text_auto_resize", "labels.toggleAutoResize", "Toggle text auto-resizing", "Alt+W"),
        edit(A::SmallerText, "decrease_font_size", "labels.decreaseFontSize", "Decrease font size", "Ctrl+Shift+,"),
        edit(A::BiggerText, "increase_font_size", "labels.increaseFontSize", "Increase font size", "Ctrl+Shift+."),
        edit(A::Fonts, "fonts", "labels.showFonts", "Show font picker", "Shift+F"),
        edit(A::Colors(true), "stroke_colors", "labels.showStroke", "Show stroke color picker", "S"),
        edit(A::Colors(false), "background_colors", "labels.showBackground", "Show background color picker", "G"),
        edit(A::Pick(false), "pick_background", "app.pick_background", "Pick background colour from canvas", "I"),
        edit(A::Pick(true), "pick_stroke", "app.pick_stroke", "Pick stroke colour from canvas", "Shift+S"),
        edit(A::Lock, "lock", "helpDialog.toggleElementLock", "Lock selection", "Ctrl+Shift+L"),
    ]
};

/// Some have a second one, as in the original.
const SECOND: [(Action, &str); 12] = [
    (Action::Tool(Tool::Select), "1"),
    (Action::Tool(Tool::Rectangle), "2"),
    (Action::Tool(Tool::Diamond), "3"),
    (Action::Tool(Tool::Ellipse), "4"),
    (Action::Tool(Tool::Arrow), "5"),
    (Action::Tool(Tool::Line), "6"),
    (Action::Tool(Tool::Draw), "7"),
    (Action::Tool(Tool::Text), "8"),
    (Action::Tool(Tool::Eraser), "0"),
    (Action::Palette, "Ctrl+Shift+P"),
    (Action::Redo, "Ctrl+Y"),
    (Action::Pick(false), "Shift+G"),
];

impl Action {
    fn text(self) -> (&'static str, &'static str) {
        match self {
            Action::Tool(tool) => TOOLS.iter().find(|i| i.tool == tool).expect("every tool").name,
            _ => SHORTCUTS[self.place()].name,
        }
    }

    pub fn name(self) -> &'static str {
        let (key, english) = self.text();
        t(key, english)
    }

    /// The same, to be put into another text.
    pub fn plain_name(self) -> &'static str {
        let (key, english) = self.text();
        plain(key, english)
    }

    fn place(self) -> usize {
        SHORTCUTS.iter().position(|s| s.action == self).expect("every action")
    }

    /// Its keys before anything is changed.
    pub fn default_keys(self) -> Option<Combo> {
        static ALL: LazyLock<Vec<Option<Combo>>> = LazyLock::new(|| SHORTCUTS.iter().map(|s| Combo::parse(s.keys)).collect());
        ALL[self.place()]
    }

    fn second_keys(self) -> Option<Combo> {
        static ALL: LazyLock<Vec<(Action, Option<Combo>)>> = LazyLock::new(|| SECOND.map(|(a, k)| (a, Combo::parse(k))).into());
        ALL.iter().find(|(a, _)| *a == self)?.1
    }

    /// These are of use on the page that's there while no drawing is open.
    pub fn works_without_drawing(self) -> bool {
        use Action::*;
        matches!(self, New | Open | Preferences | Shortcuts | Dark | Palette)
    }

    /// These don't change the drawing.
    pub fn works_in_view_mode(self) -> bool {
        use Action::*;
        let tool = matches!(self, Tool(crate::app::Tool::Hand | crate::app::Tool::Laser));
        let view = matches!(self, ZoomIn | ZoomOut | ResetZoom | Fit | FitSelection | Grid | Zen | View | Minimap | Present | Page(..) | Numbers);
        let file = matches!(self, Save | SaveAs | Close | NextTab | PreviousTab | Export | CopyPng | CopySvg);
        tool || view || file || self.works_without_drawing()
    }

    /// These are of use while writing a text as well.
    pub fn works_while_typing(self) -> bool {
        use Action::*;
        matches!(self, New | Open | Save | SaveAs | Close | NextTab | PreviousTab | Preferences | Find | Palette)
    }

    /// And these while writing on the canvas.
    pub fn changes_text(self) -> bool {
        matches!(self, Action::SmallerText | Action::BiggerText | Action::AutoSize)
    }
}

/// Keys that are pressed together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combo {
    ctrl: bool,
    alt: bool,
    shift: bool,
    key: Key,
}

/// What's written on a key, as far as that's a sign.
fn sign(k: Key) -> Option<&'static str> {
    Some(match k {
        Key::Plus => "+",
        Key::Minus => "-",
        Key::Comma => ",",
        Key::Period => ".",
        Key::Slash => "/",
        Key::Backslash => "\\",
        Key::Semicolon => ";",
        Key::Colon => ":",
        Key::Quote => "'",
        Key::Backtick => "`",
        Key::Pipe => "|",
        Key::Questionmark => "?",
        Key::Exclamationmark => "!",
        Key::OpenBracket => "[",
        Key::CloseBracket => "]",
        Key::OpenCurlyBracket => "{",
        Key::CloseCurlyBracket => "}",
        Key::Equals => "=",
        _ => return None,
    })
}

fn key_name(k: Key) -> &'static str {
    sign(k).unwrap_or(k.name())
}

fn is_letter(k: Key) -> bool {
    (Key::A..=Key::Z).contains(&k)
}

/// Letters, digits and signs.
fn is_character(k: Key) -> bool {
    key_name(k).len() == 1
}

/// Signs that take no Shift on an American keyboard. Not the semicolon: that's what Shift and the
/// comma make on many others.
fn has_own_key(k: Key) -> bool {
    use Key::*;
    matches!(k, Comma | Period | Slash | Quote | Minus | Equals | OpenBracket | CloseBracket | Backslash | Backtick)
}

impl Combo {
    pub fn new(key: Key, m: Modifiers) -> Self {
        // the same key on most keyboards; and whether these take Shift depends on the keyboard
        let key = if key == Key::Equals { Key::Plus } else { key };
        let shift = m.shift && !matches!(key, Key::Plus | Key::Questionmark);
        // on a Mac it's Cmd, but Cmd+Tab never gets here
        let ctrl = m.command || m.ctrl && key == Key::Tab;
        Combo { ctrl, alt: m.alt, shift, key }
    }

    /// What was pressed, and what else that may stand for, the likeliest first: signs are on other
    /// keys, or missing, on many keyboards, so that the place of a key counts too.
    pub fn pressed(key: Key, physical: Option<Key>, m: Modifiers) -> Vec<Combo> {
        let has_place = |p: &Key| is_character(key) && is_character(*p) && !is_letter(key) && !is_letter(*p);
        let place = physical.filter(has_place);
        if m.shift && key == Key::Slash && place.is_none_or(|p| p == key) {
            return vec![Combo::new(Key::Questionmark, m)];
        }
        let with_more = m.shift && (m.command || m.alt);
        match place {
            // some signs only come with Shift, like the / of French and German keyboards
            Some(p) if with_more && p != key && has_own_key(key) => {
                vec![Combo::new(key, m), Combo::new(key, Modifiers { shift: false, ..m }), Combo::new(p, m)]
            }
            // Shift+1 rather than the sign that makes
            Some(p) if m.shift && !matches!(key, Key::Questionmark | Key::Plus) => vec![Combo::new(p, m)],
            Some(p) if p != key => vec![Combo::new(key, m), Combo::new(p, m)],
            // French keyboards have the comma there, and this is what it makes with Shift
            None if with_more && key == Key::Questionmark && physical == Some(Key::M) => vec![Combo::new(Key::Comma, m)],
            _ => vec![Combo::new(key, m)],
        }
    }

    pub fn is(self, key: Key) -> bool {
        self == Combo::new(key, Modifiers::NONE)
    }

    /// Whether it can be chosen. The others do something fixed here, or in Windows.
    pub fn is_free(self) -> bool {
        match self.key {
            // cut, copy and paste
            Key::C | Key::X | Key::V => !self.ctrl || self.alt || self.shift,
            Key::F4 => !self.alt,
            // move the selection, or make flowcharts
            Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown => self.ctrl && (self.shift || self.alt),
            // goes from button to button
            Key::Tab => self.ctrl,
            Key::Home | Key::End | Key::PageUp | Key::PageDown => true,
            // alone they delete the selection
            Key::Delete | Key::Backspace => self.ctrl,
            // alone it's for writing in a shape
            Key::Enter => self.ctrl,
            k => is_character(k) || (Key::F1..=Key::F24).contains(&k),
        }
    }

    /// Whether it's of no use for writing.
    pub fn is_free_while_typing(self) -> bool {
        use Key::*;
        let edits = matches!(self.key, A | Y | Z | ArrowLeft | ArrowRight | ArrowUp | ArrowDown | Home | End | Delete | Backspace | Enter);
        self.ctrl && !self.alt && !edits || (F1..=F24).contains(&self.key)
    }

    fn write(self, key: &str) -> String {
        let mut s = String::new();
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")] {
            if on {
                s += name;
            }
        }
        s + key
    }

    /// As it's shown.
    pub fn label(self) -> String {
        crate::lang::keys(&self.write(match self.key {
            Key::ArrowLeft => plain("labels.left", "Left"),
            Key::ArrowRight => plain("labels.right", "Right"),
            Key::ArrowUp => plain("app.up", "Up"),
            Key::ArrowDown => plain("app.down", "Down"),
            k => key_name(k),
        }))
    }

    fn parse(s: &str) -> Option<Self> {
        let mut m = Modifiers::NONE;
        let mut rest = s;
        for (name, part) in [("Ctrl+", Modifiers::COMMAND), ("Alt+", Modifiers::ALT), ("Shift+", Modifiers::SHIFT)] {
            if let Some(r) = rest.strip_prefix(name) {
                (rest, m) = (r, m | part);
            }
        }
        Key::ALL.iter().find(|k| key_name(**k) == rest).map(|k| Combo::new(*k, m))
    }
}

/// The shortcuts as the user has them: only what was changed, `None` being without one.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(from = "BTreeMap<String, String>", into = "BTreeMap<String, String>")]
pub struct Keys(Vec<(Action, Option<Combo>)>);

impl From<BTreeMap<String, String>> for Keys {
    /// The file may have been edited, or be from another version: what makes no sense is left out.
    fn from(file: BTreeMap<String, String>) -> Self {
        let mut out = Keys::default();
        for s in &SHORTCUTS {
            let Some(keys) = file.get(s.id) else { continue };
            let combo = Combo::parse(keys).filter(|c| c.is_free());
            let twice = combo.is_some() && out.0.iter().any(|(_, c)| *c == combo);
            if combo.is_some() && !twice || keys.is_empty() {
                out.0.push((s.action, combo));
            }
        }
        out
    }
}

impl From<Keys> for BTreeMap<String, String> {
    fn from(keys: Keys) -> Self {
        let text = |c: Option<Combo>| c.map_or(String::new(), |c| c.write(key_name(c.key)));
        keys.0.into_iter().map(|(a, c)| (SHORTCUTS[a.place()].id.to_string(), text(c))).collect()
    }
}

impl Keys {
    pub fn get(&self, action: Action) -> Option<Combo> {
        if let Some((_, c)) = self.0.iter().find(|(a, _)| *a == action) {
            return *c;
        }
        // what the user chose for something else is no longer its own
        action.default_keys().filter(|d| !self.0.iter().any(|(_, c)| c.as_ref() == Some(d)))
    }

    /// The second one, which goes when the user changes the first, or has it for something else.
    pub fn second(&self, action: Action) -> Option<Combo> {
        action.second_keys().filter(|s| !self.0.iter().any(|(a, c)| *a == action || c.as_ref() == Some(s)))
    }

    /// Empty if it has none.
    pub fn label(&self, action: Action) -> String {
        self.get(action).map_or(String::new(), Combo::label)
    }

    /// What has this shortcut.
    pub fn user(&self, combo: Combo) -> Option<Action> {
        SHORTCUTS.iter().map(|s| s.action).find(|a| self.get(*a) == Some(combo) || self.second(*a) == Some(combo))
    }

    /// What a press of a key is to do.
    pub fn find(&self, key: Key, physical: Option<Key>, m: Modifiers) -> Option<Action> {
        // on a Mac that's another key than Cmd, and with it a letter isn't the tool's
        if m.ctrl && !m.command && key != Key::Tab {
            return None;
        }
        Combo::pressed(key, physical, m).into_iter().find_map(|c| self.user(c))
    }

    /// Gives it a shortcut, taking that from what had it.
    pub fn set(&mut self, action: Action, combo: Option<Combo>) {
        self.0.retain(|(a, _)| *a != action);
        for (_, c) in &mut self.0 {
            if combo.is_some() && *c == combo {
                *c = None;
            }
        }
        if combo != action.default_keys() {
            self.0.push((action, combo));
        }
        self.0.retain(|(a, c)| *c != a.default_keys());
    }

    pub fn is_changed(&self, action: Action) -> bool {
        self.get(action) != action.default_keys()
    }

    pub fn any_changed(&self) -> bool {
        !self.0.is_empty()
    }

    pub fn reset(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: Modifiers = Modifiers::COMMAND;
    const SHIFT: Modifiers = Modifiers::SHIFT;

    fn no_two_the_same(k: &Keys) {
        let all: Vec<Combo> = SHORTCUTS.iter().flat_map(|s| [k.get(s.action), k.second(s.action)]).flatten().collect();
        for (i, c) in all.iter().enumerate() {
            assert!(!all[..i].contains(c), "{c:?}");
        }
    }

    #[test]
    fn the_defaults_are_right() {
        let k = Keys::default();
        no_two_the_same(&k);
        for (i, s) in SHORTCUTS.iter().enumerate() {
            assert_eq!(s.action.place(), i, "{} is there twice", s.id);
            assert_eq!(k.label(s.action), crate::lang::keys(s.keys));
            assert!(k.get(s.action).is_none_or(Combo::is_free), "{}", s.id);
            assert!(!s.action.works_while_typing() || k.get(s.action).unwrap().is_free_while_typing(), "{}", s.id);
            assert!(!s.action.name().is_empty());
        }
        for (a, keys) in SECOND {
            assert_eq!(k.second(a).map(Combo::label), Some(crate::lang::keys(keys)));
            assert!(k.second(a).is_some_and(Combo::is_free), "{keys}");
        }
        assert!(TOOLS.iter().all(|i| SHORTCUTS.iter().any(|s| s.action == Action::Tool(i.tool))));
    }

    #[test]
    fn no_two_things_share_a_shortcut() {
        let mut k = Keys::default();
        let (d, u) = (Combo::parse("Ctrl+D"), Combo::parse("Ctrl+U"));
        k.set(Action::Group, d);
        no_two_the_same(&k);
        assert_eq!((k.get(Action::Group), k.get(Action::Duplicate)), (d, None));
        k.set(Action::Duplicate, u);
        k.set(Action::Lock, u);
        no_two_the_same(&k);
        assert_eq!((k.get(Action::Lock), k.get(Action::Duplicate)), (u, None));
        // it can have its own back
        k.set(Action::Duplicate, d);
        no_two_the_same(&k);
        assert_eq!((k.get(Action::Duplicate), k.get(Action::Group)), (d, None));
        k.set(Action::Undo, None);
        assert_eq!(k.find(Key::Z, None, CTRL), None);
        let s = serde_json::to_string(&k).unwrap();
        assert_eq!(s, r#"{"group":"","lock":"Ctrl+U","undo":""}"#);
        let again: Keys = serde_json::from_str(&s).unwrap();
        assert!(SHORTCUTS.iter().all(|s| again.get(s.action) == k.get(s.action)));
        k.reset();
        assert!(!k.any_changed() && k.get(Action::Undo) == Combo::parse("Ctrl+Z"));
    }

    #[test]
    fn a_second_shortcut_gives_way() {
        let mut k = Keys::default();
        let y = Combo::parse("Ctrl+Y");
        assert_eq!((k.user(y.unwrap()), k.find(Key::Z, None, CTRL | SHIFT)), (Some(Action::Redo), Some(Action::Redo)));
        // to something else that's given it
        k.set(Action::Grid, y);
        no_two_the_same(&k);
        assert_eq!((k.user(y.unwrap()), k.second(Action::Redo)), (Some(Action::Grid), None));
        assert_eq!(k.label(Action::Redo), crate::lang::keys("Ctrl+Shift+Z"));
        k.set(Action::Grid, Combo::parse("Ctrl+'"));
        assert_eq!(k.second(Action::Redo), y);
        // and to what's chosen instead of the first
        k.set(Action::Redo, Combo::parse("Ctrl+U"));
        assert_eq!((k.second(Action::Redo), k.user(y.unwrap())), (None, None));
        k.set(Action::Redo, y);
        no_two_the_same(&k);
        assert_eq!((k.get(Action::Redo), k.find(Key::Z, None, CTRL | SHIFT)), (y, None));
        k.set(Action::Redo, None);
        assert_eq!(k.user(y.unwrap()), None);
        k.reset();
        assert_eq!(k.second(Action::Redo), y);
    }

    #[test]
    fn a_damaged_file_does_no_harm() {
        let s = r#"{"undo":"Ctrl+U","redo":"Ctrl+U","lock":"Ctrl+C","grid":"nonsense","of_the_future":"J","save":"Ctrl+D"}"#;
        let k: Keys = serde_json::from_str(s).unwrap();
        no_two_the_same(&k);
        assert_eq!((k.label(Action::Undo), k.label(Action::Redo)), (crate::lang::keys("Ctrl+U"), crate::lang::keys("Ctrl+Shift+Z")));
        assert_eq!(k.label(Action::Save), crate::lang::keys("Ctrl+D"));
        assert_eq!(k.label(Action::Duplicate), "");
        assert_eq!(k.label(Action::Lock), crate::lang::keys("Ctrl+Shift+L"));
        assert_eq!(k.label(Action::Grid), crate::lang::keys("Ctrl+'"));
    }

    /// Signs are elsewhere on other keyboards.
    #[test]
    fn other_keyboards_work() {
        let k = Keys::default();
        let find = |key, physical, m| k.find(key, Some(physical), m);
        let shift_ctrl = CTRL | SHIFT;
        // American
        assert_eq!(find(Key::Exclamationmark, Key::Num1, SHIFT), Some(Action::Fit));
        assert_eq!(find(Key::Num2, Key::Num2, SHIFT), Some(Action::FitSelection));
        assert_eq!(find(Key::Questionmark, Key::Slash, SHIFT), Some(Action::Shortcuts));
        assert_eq!(find(Key::OpenCurlyBracket, Key::OpenBracket, shift_ctrl), Some(Action::Order(Order::Back)));
        assert_eq!(find(Key::Equals, Key::Equals, CTRL), Some(Action::ZoomIn));
        assert_eq!(find(Key::Plus, Key::Equals, shift_ctrl), Some(Action::ZoomIn));
        // German: + is where ] is, - is where / is, and ü where [ is
        assert_eq!(find(Key::Plus, Key::CloseBracket, CTRL), Some(Action::ZoomIn));
        assert_eq!(find(Key::Minus, Key::Slash, CTRL), Some(Action::ZoomOut));
        assert_eq!(find(Key::OpenBracket, Key::OpenBracket, CTRL), Some(Action::Order(Order::Backward)));
        assert_eq!(find(Key::Questionmark, Key::Minus, SHIFT), Some(Action::Shortcuts));
        assert_eq!(find(Key::Slash, Key::Num7, SHIFT), None);
        assert_eq!(find(Key::Z, Key::Y, CTRL), Some(Action::Undo));
        // French: A is where Q is, and digits need Shift
        assert_eq!(find(Key::A, Key::Q, Modifiers::NONE), Some(Action::Tool(Tool::Arrow)));
        assert_eq!(find(Key::Num1, Key::Num1, SHIFT), Some(Action::Fit));
        // without it there are signs on them, and a few of those are known
        assert_eq!(find(Key::Num1, Key::Num1, Modifiers::NONE), Some(Action::Tool(Tool::Select)));
        assert_eq!(find(Key::Quote, Key::Num4, Modifiers::NONE), Some(Action::Tool(Tool::Ellipse)));
        assert_eq!(find(Key::Minus, Key::Num6, Modifiers::NONE), Some(Action::Tool(Tool::Line)));
        assert_eq!(find(Key::Comma, Key::M, CTRL), Some(Action::Preferences));
        // the / . and , of French ones: Shift and the keys of . , and M
        let shift_alt = Modifiers::ALT | SHIFT;
        assert_eq!(find(Key::Slash, Key::Period, shift_ctrl), Some(Action::Palette));
        assert_eq!(find(Key::Slash, Key::Period, shift_alt), Some(Action::Numbers));
        assert_eq!(find(Key::Period, Key::Comma, shift_ctrl), Some(Action::BiggerText));
        assert_eq!(find(Key::Questionmark, Key::M, shift_ctrl), Some(Action::SmallerText));
        assert_eq!(find(Key::Questionmark, Key::M, SHIFT), Some(Action::Shortcuts));
        assert_eq!(find(Key::Num0, Key::Num0, CTRL), Some(Action::ResetZoom));
        // and of German and American ones
        assert_eq!(find(Key::Slash, Key::Num7, shift_ctrl), Some(Action::Palette));
        assert_eq!(find(Key::Colon, Key::Period, shift_ctrl), Some(Action::BiggerText));
        assert_eq!(find(Key::Semicolon, Key::Comma, shift_ctrl), Some(Action::SmallerText));
        assert_eq!(find(Key::Period, Key::Period, shift_ctrl), Some(Action::BiggerText));
        assert_eq!(find(Key::Comma, Key::Comma, shift_ctrl), Some(Action::SmallerText));
        assert_eq!(find(Key::Slash, Key::Slash, CTRL), Some(Action::Palette));
        // what's chosen on such a keyboard works there
        let mut own = Keys::default();
        let chosen = Combo::pressed(Key::Slash, Some(Key::Period), shift_ctrl)[0];
        own.set(Action::Grid, Some(chosen));
        assert_eq!(own.find(Key::Slash, Some(Key::Period), shift_ctrl), Some(Action::Grid));
        let mut none = Keys::default();
        none.set(Action::Tool(Tool::Arrow), None);
        assert_eq!(none.find(Key::A, Some(Key::Q), Modifiers::NONE), None);
    }

    /// Cmd+Tab is the system's there, so that it's Ctrl for tabs, and Cmd for all else.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_mac_has_its_own_keys() {
        let k = Keys::default();
        assert_eq!(k.find(Key::Tab, None, Modifiers::CTRL), Some(Action::NextTab));
        assert_eq!(k.find(Key::Tab, None, Modifiers::CTRL | Modifiers::SHIFT), Some(Action::PreviousTab));
        assert_eq!(k.find(Key::S, None, Modifiers::CTRL), None);
        assert_eq!(k.find(Key::S, None, Modifiers::MAC_CMD | Modifiers::COMMAND), Some(Action::Save));
        let labels = [Action::PreviousTab, Action::Save, Action::CopyStyle].map(|a| k.label(a));
        assert_eq!(labels, ["Ctrl+Shift+Tab", "Cmd+S", "Cmd+Option+C"]);
    }
}
