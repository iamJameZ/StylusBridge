//! The library: things to draw with again, in a panel beside the canvas. What the user keeps is in
//! one file, and each public library that was added in a file of its own, all as the original has them.

use crate::app::{App, Ask, Dialog, Tool, cant_open, file_name, private_dir, write_file, write_file_with};
use crate::browse::Browse;
use crate::editor::same_elements;
use crate::geom::*;
use crate::icons;
use crate::lang::{fill, fill_plain, plain, t, visual};
use crate::model::*;
use crate::originals;
use crate::raster;
use crate::shape;
use crate::side::Side;
use crate::ui::{Naming, accent, danger_item, first_button, icon_button, item, paragraph, search_box, wrapped};
use egui::{Align2, Color32, Context, CornerRadius, FontId, Key, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};
use serde::ser::SerializeMap;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Instant;

const MISSING: &str = "The full image is missing from the library folder";
const COLUMNS: usize = 3;
/// The height of a name.
const NAME: f32 = 20.0;
/// How far apart several things are put on the canvas.
const APART: f64 = 50.0;
const ENDING: &str = "excalidrawlib";
/// How many bytes a file can have to be read without the window waiting for it.
const LARGE: u64 = 4_000_000;

/// Something to draw with.
#[derive(Clone, Debug, Default)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub elements: Arc<Vec<Arc<Element>>>,
    /// Image payloads referenced by `elements`. Those of large ones are only previews.
    pub files: Files,
    /// Whether it's from a public library.
    pub published: bool,
    /// What that is called, if it was added here.
    pub library: String,
    created: i64,
}

fn same_file(a: &FileData, b: &FileData) -> bool {
    match (originals::name(a), originals::name(b)) {
        (None, None) => a.mime_type == b.mime_type && a.data_url == b.data_url,
        (a, b) => a == b,
    }
}

fn collect_files(elements: &[Arc<Element>], source: &Files) -> Files {
    elements
        .iter()
        .filter_map(|e| e.file_id.as_ref())
        .filter_map(|id| source.get(id).map(|f| (id.clone(), f.clone())))
        .collect()
}

fn same_item(a: &Item, b: &Item) -> bool {
    same_elements(&a.elements, &b.elements)
        && a.elements.iter().filter_map(|e| e.file_id.as_ref()).all(|id| {
            match (a.files.get(id), b.files.get(id)) {
                (Some(x), Some(y)) => same_file(x, y),
                (None, None) => true,
                _ => false,
            }
        })
}

/// Rewrites `file_id`s when `existing` already maps the same key to different data,
/// and shares `Arc<FileData>` when an identical payload is already in `existing`.
fn resolve_file_conflicts(elements: &mut [Arc<Element>], files: &mut Files, existing: &Files) {
    let mut remapped: HashMap<String, String> = HashMap::new();
    for e in elements.iter_mut() {
        let Some(id) = e.file_id.clone() else { continue };
        let Some(file) = files.get(&id).cloned() else { continue };
        let Some(other) = existing.get(&id) else { continue };
        if same_file(&file, other) {
            files.insert(id, other.clone());
            continue;
        }
        let next = remapped.entry(id).or_insert_with(|| {
            let mut next = new_id();
            while existing.contains_key(&next) || files.contains_key(&next) {
                next = new_id();
            }
            files.insert(next.clone(), file.clone());
            next
        });
        Arc::make_mut(e).file_id = Some(next.clone());
    }
    for old in remapped.keys() {
        files.remove(old);
    }
}

/// Image data that's told apart by what's in it, and not by its id.
struct Content(Arc<FileData>);

impl PartialEq for Content {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || same_file(&self.0, &other.0)
    }
}

impl Eq for Content {}

impl Hash for Content {
    /// There can be many megabytes, for which a checksum is faster. Comparing looks at everything.
    fn hash<H: Hasher>(&self, state: &mut H) {
        if let Some(name) = originals::name(&self.0) {
            return name.hash(state);
        }
        state.write_usize(self.0.data_url.len());
        state.write_u32(crc32fast::hash(self.0.data_url.as_bytes()));
    }
}

/// Keeps the same image data in memory only once.
#[derive(Default)]
struct Shared(HashSet<Content>);

impl Shared {
    fn of(files: &Files) -> Self {
        Shared(files.values().cloned().map(Content).collect())
    }

    /// Replaces what's known already, and remembers the rest.
    fn share(&mut self, files: &mut Files) {
        for f in files.values_mut() {
            let c = Content(f.clone());
            match self.0.get(&c) {
                Some(known) => *f = known.0.clone(),
                None => drop(self.0.insert(c)),
            }
        }
    }
}

/// Makes files that come from outside fit with those that are there, for each item of them.
fn settle_files(items: &mut [Item], mut known: Files) {
    let mut shared = Shared::of(&known);
    for i in items.iter_mut().filter(|i| !i.files.is_empty()) {
        let mut elements = (*i.elements).clone();
        resolve_file_conflicts(&mut elements, &mut i.files, &known);
        shared.share(&mut i.files);
        i.elements = Arc::new(elements);
        known.extend(i.files.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
}

/// Puts large images in files of their own, and leaves previews of them. Gives whether there were any.
fn keep_originals(items: &mut [Item], library: Option<&Path>) -> bool {
    let Some(library) = library else { return false };
    struct Job {
        file: Arc<FileData>,
        part: f64,
        places: Vec<(usize, String)>,
    }
    let mut jobs: Vec<Job> = vec![];
    let mut known: HashMap<*const FileData, usize> = HashMap::new();
    for (n, i) in items.iter().enumerate() {
        for (id, f) in i.files.iter().filter(|(_, f)| originals::is_large(f)) {
            let at = *known.entry(Arc::as_ptr(f)).or_insert_with(|| {
                jobs.push(Job { file: f.clone(), part: 1.0, places: vec![] });
                jobs.len() - 1
            });
            // one that's cropped needs more detail
            let crops = i.elements.iter().filter(|e| e.file_id.as_ref() == Some(id)).filter_map(|e| e.crop.as_ref());
            let part = crops.map(|c| (c.width / c.natural_width).max(c.height / c.natural_height)).filter(|p| *p > 0.0);
            jobs[at].part = part.fold(jobs[at].part, f64::min);
            jobs[at].places.push((n, id.clone()));
        }
    }
    if jobs.is_empty() {
        return false;
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || {
        let mut out = vec![];
        while let Some(j) = jobs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            out.extend(originals::keep(library, &j.file, j.part).map(|f| (j, Arc::new(f))));
        }
        out
    };
    let most = std::thread::available_parallelism().map_or(1, |n| n.get()).min(6).min(jobs.len());
    let done: Vec<_> = std::thread::scope(|s| {
        let others: Vec<_> = (1..most).map(|_| s.spawn(work)).collect();
        let own = work();
        own.into_iter().chain(others.into_iter().flat_map(|t| t.join().unwrap_or_default())).collect()
    });
    for (n, id, f) in done.iter().flat_map(|(j, f)| j.places.iter().map(move |(n, id)| (*n, id, f))) {
        items[n].files.insert(id.clone(), f.clone());
    }
    !done.is_empty()
}

/// The files with the images that these have previews of.
fn names_of<'a>(items: impl IntoIterator<Item = &'a Item>) -> HashSet<String> {
    items.into_iter().flat_map(|i| i.files.values()).filter_map(|f| originals::name(f)).map(Into::into).collect()
}

impl Item {
    /// With its images as they were, if they're all there.
    fn whole(&self, library: Option<&Path>) -> Option<Item> {
        let load = |(id, f): (&String, &Arc<FileData>)| Some((id.clone(), originals::load(library, f)?));
        let files = self.files.iter().map(load).collect::<Option<_>>()?;
        Some(Item { files, ..self.clone() })
    }

    fn bounds(&self) -> Bounds {
        self.elements.iter().fold(Bounds::EMPTY, |b, e| b.union(shape::scene_bounds(e)))
    }

    fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "status": if self.published { "published" } else { "unpublished" },
            "created": self.created,
            "name": self.name,
            "elements": self.elements.iter().map(|e| e.to_json()).collect::<Vec<_>>(),
        })
    }
}

/// Whether a file is a library and not a drawing.
pub fn is_library(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ENDING))
}

fn not_a_library() -> String {
    plain("errors.importLibraryError", "Couldn't load library").into()
}

/// Reads a library from elsewhere. What has no name in it is left without one.
pub fn parse(text: &str) -> Result<Vec<Item>, String> {
    let mut v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("{} ({e})", not_a_library()))?;
    let mut items = read_items(&mut v)?;
    items.iter_mut().for_each(|i| originals::distrust(&mut i.files));
    Ok(items)
}

fn read_items(v: &mut Value) -> Result<Vec<Item>, String> {
    if v["type"] != ENDING {
        return Err(not_a_library());
    }
    let all_files = files_from_json(&mut v["files"]);
    // the first version had only lists of elements
    let list = v["libraryItems"].as_array().or_else(|| v["library"].as_array()).ok_or_else(not_a_library)?;
    let mut seen = HashSet::new();
    let items = list.iter().filter_map(|i| {
        let raw = i.as_array().or_else(|| i["elements"].as_array())?;
        let elements: Vec<_> =
            raw.iter().filter_map(Element::from_json).filter(|e| !e.is_deleted).map(Arc::new).collect();
        let files = collect_files(&elements, &all_files);
        let id = i["id"].as_str().filter(|id| !id.is_empty()).map_or_else(new_id, Into::into);
        let id = if seen.insert(id.clone()) { id } else { new_id() };
        let item = Item {
            id,
            name: i["name"].as_str().unwrap_or_default().trim().into(),
            elements: Arc::new(elements),
            files,
            published: i["status"] == "published",
            library: String::new(),
            created: i["created"].as_i64().unwrap_or_else(now_ms),
        };
        (!item.bounds().is_empty()).then_some(item)
    });
    Ok(items.collect())
}

/// What a file with these things has in it: the things, and their images.
fn contents<'a>(items: impl Iterator<Item = &'a Item>) -> (Vec<Value>, Files) {
    let mut library_items = vec![];
    let mut files = Files::new();
    for item in items {
        library_items.push(item.to_json());
        for id in item.elements.iter().filter_map(|e| e.file_id.as_ref()) {
            if let Some(f) = item.files.get(id) {
                files.entry(id.clone()).or_insert_with(|| f.clone());
            }
        }
    }
    (library_items, files)
}

/// The file with these things, which the web app opens as well. Large images are only previews.
pub fn to_file<'a>(items: impl Iterator<Item = &'a Item>) -> Value {
    let (library_items, files) = contents(items);
    let mut v = json!({
        "type": ENDING,
        "version": 2,
        "source": "excalidraw-rs",
        "libraryItems": library_items,
    });
    if !files.is_empty() {
        v["files"] = files_to_json(&files);
    }
    v
}

/// A library for elsewhere, with all images as they were.
#[derive(serde::Serialize)]
struct Export<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    version: u8,
    source: &'a str,
    #[serde(rename = "libraryItems")]
    items: Vec<Value>,
    #[serde(skip_serializing_if = "Whole::is_empty")]
    files: Whole<'a>,
}

/// Reads the images one after the other while they're written, as they can be large.
struct Whole<'a> {
    files: Files,
    library: Option<&'a Path>,
    missing: &'a Cell<bool>,
}

impl Whole<'_> {
    fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

impl serde::Serialize for Whole<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(self.files.len()))?;
        for (id, f) in &self.files {
            // the preview is better than nothing
            let mut one = Files::from([(id.clone(), originals::load(self.library, f).unwrap_or_else(|| {
                self.missing.set(true);
                f.clone()
            }))]);
            originals::distrust(&mut one);
            map.serialize_entry(id, &files_to_json(&one)[id])?;
        }
        map.end()
    }
}

/// How saving a library went.
struct Exported {
    images: bool,
    /// Whether some were only there as previews.
    missing: bool,
}

fn export(path: &Path, items: &[Item], library: Option<&Path>) -> std::io::Result<Exported> {
    let (items, files) = contents(items.iter());
    let (images, missing) = (!files.is_empty(), Cell::new(false));
    let whole = Whole { files, library, missing: &missing };
    let all = Export { kind: ENDING, version: 2, source: "excalidraw-rs", items, files: whole };
    write_file_with(path, |f| {
        let mut w = std::io::BufWriter::new(f);
        serde_json::to_writer_pretty(&mut w, &all)?;
        w.flush()
    })?;
    Ok(Exported { images, missing: missing.get() })
}

/// What was done with a library file, aside if it's large.
enum Done {
    Read(PathBuf, Result<Vec<Item>, String>),
    Saved(PathBuf, Vec<String>, std::io::Result<Exported>),
}

/// What the text in it says, if that's of use as a name.
fn written(elements: &[Arc<Element>]) -> Option<String> {
    let frame = elements.iter().filter(|e| e.kind == Kind::Frame).filter_map(|e| e.name.clone());
    let texts = elements.iter().filter(|e| e.is_text()).map(|e| e.source_text().to_string());
    let line = |s: String| s.lines().map(str::trim).find(|l| l.chars().filter(|c| c.is_alphanumeric()).count() > 1).map(String::from);
    let name = frame.chain(texts).find_map(line)?;
    Some(name.chars().take(40).collect::<String>().trim_end().into())
}

/// Gives names to those that have none: what's written in them, or the lowest number that's free. The user's own
/// things and the published ones are numbered apart, as they're shown.
fn name_all(items: &mut [Item], others: &[Item]) {
    let key = |i: &Item| (i.published, i.name.clone());
    for i in items.iter_mut().filter(|i| i.name.is_empty()) {
        i.name = written(&i.elements).unwrap_or_default();
    }
    let taken: HashSet<(bool, String)> = others.iter().chain(items.iter()).map(key).collect();
    let number = |n: usize| fill_plain("app.item", "Item {number}", &[("number", &n.to_string())]);
    let (mut own, mut published) = ((1..).map(number), (1..).map(number));
    for i in items.iter_mut().filter(|i| i.name.is_empty()) {
        let numbers = if i.published { &mut published } else { &mut own };
        i.name = numbers.find(|n| !taken.contains(&(i.published, n.clone()))).expect("some are free");
    }
}

/// A public library that was added.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Origin {
    /// Its address on the site, which no other one has.
    pub source: String,
    pub name: String,
    pub authors: String,
    pub(crate) added: i64,
}

/// What's in one file.
#[derive(Default)]
struct Shelf {
    /// Nothing for what the user keeps.
    origin: Option<Origin>,
    items: Vec<Item>,
}

/// All there is, the user's own first and then the public ones, the last one added first.
struct Store {
    dir: Option<PathBuf>,
    shelves: Vec<Shelf>,
}

impl Store {
    fn read(dir: Option<PathBuf>) -> Store {
        let mut own = Shelf::default();
        let mut others = vec![];
        for f in dir.as_ref().and_then(|d| d.read_dir().ok()).into_iter().flatten().flatten() {
            let path = f.path();
            if !is_library(&path) {
                continue;
            }
            let read = std::fs::read_to_string(&path).map_err(|e| e.to_string());
            let read = read.and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()));
            let items = read.and_then(|mut v| Ok((read_items(&mut v)?, v["from"].take())));
            let is_own = path.file_stem().is_some_and(|n| n == "personal");
            match items {
                Ok((items, _)) if is_own => own.items = items,
                Ok((mut items, from)) => {
                    let text = |k: &str| from[k].as_str().unwrap_or_default().to_string();
                    let added = from["added"].as_i64().unwrap_or(0);
                    let origin = Origin { source: text("source"), name: text("name"), authors: text("authors"), added };
                    items.iter_mut().for_each(|i| i.library = origin.name.clone());
                    if !origin.source.is_empty() {
                        others.push(Shelf { origin: Some(origin), items });
                    }
                }
                Err(e) => {
                    eprintln!("{} can't be read: {e}", path.display());
                    // it isn't written over, as someone may be able to mend it
                    if is_own {
                        let _ = std::fs::rename(&path, path.with_extension(format!("{ENDING}.damaged-{}", now_ms())));
                    }
                }
            }
        }
        others.sort_by_key(|s| std::cmp::Reverse(s.origin.as_ref().map(|o| o.added)));
        let mut store = Store { dir, shelves: std::iter::once(own).chain(others).collect() };
        for i in 0..store.shelves.len() {
            // large images that are still in the library's own file
            if keep_originals(&mut store.shelves[i].items, store.dir.as_deref())
                && let Err(e) = store.write(i)
            {
                eprintln!("the library can't be written: {e}");
            }
        }
        let mut shared = Shared::default();
        store.shelves.iter_mut().flat_map(|s| &mut s.items).for_each(|i| shared.share(&mut i.files));
        store
    }

    fn items(&self) -> impl Iterator<Item = &Item> {
        self.shelves.iter().flat_map(|s| &s.items)
    }

    fn all_files(&self, skip_source: Option<&str>) -> Files {
        let mut out = Files::new();
        for s in self.shelves.iter().filter(|s| {
            skip_source.is_none_or(|skip| s.origin.as_ref().is_none_or(|o| o.source != skip))
        }) {
            for i in &s.items {
                out.extend(collect_files(&i.elements, &i.files));
            }
        }
        out
    }

    fn get(&self, id: &str) -> Option<&Item> {
        self.items().find(|i| i.id == id)
    }

    fn file(&self, origin: Option<&Origin>) -> Option<PathBuf> {
        let name = match origin {
            None => "personal".into(),
            // the address comes from outside
            Some(o) => {
                let safe = |c: char| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '+' };
                let name: String = o.source.trim_end_matches(".excalidrawlib").chars().map(safe).take(150).collect();
                format!("from-{name}")
            }
        };
        Some(self.dir.as_ref()?.join(format!("{name}.{ENDING}")))
    }

    fn write(&self, shelf: usize) -> std::io::Result<()> {
        let s = &self.shelves[shelf];
        let Some(file) = self.file(s.origin.as_ref()) else { return Ok(()) };
        let mut v = to_file(s.items.iter());
        if let Some(o) = &s.origin {
            v["from"] = json!({ "source": o.source, "name": o.name, "authors": o.authors, "added": o.added });
        }
        private_dir(file.parent().expect("it's in a folder"))?;
        write_file(&file, v.to_string().as_bytes())
    }

    /// Deletes those of these images that nothing here has anymore.
    fn drop_originals(&self, names: &HashSet<String>) {
        if let Some(dir) = &self.dir {
            names.difference(&names_of(self.items())).for_each(|n| originals::delete(dir, n));
        }
    }

    /// Takes these out, and libraries that have nothing left.
    fn remove(&mut self, ids: &HashSet<String>) -> std::io::Result<()> {
        let mut result = Ok(());
        let images = names_of(self.items().filter(|i| ids.contains(&i.id)));
        for i in (0..self.shelves.len()).rev() {
            let had = self.shelves[i].items.len();
            self.shelves[i].items.retain(|i| !ids.contains(&i.id));
            if self.shelves[i].items.len() == had {
                continue;
            }
            let done = if i > 0 && self.shelves[i].items.is_empty() { self.drop_shelf(i) } else { self.write(i) };
            result = result.and(done);
        }
        if result.is_ok() {
            self.drop_originals(&images);
        }
        result
    }

    fn drop_shelf(&mut self, i: usize) -> std::io::Result<()> {
        let s = self.shelves.remove(i);
        let Some(file) = self.file(s.origin.as_ref()) else { return Ok(()) };
        std::fs::remove_file(file).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
    }
}

enum State {
    /// Nobody asked for it yet.
    Asleep,
    Coming(Receiver<Store>),
    Here(Store),
}

/// What the app has for its library.
pub struct Library {
    /// Whether the panel is there.
    pub open: bool,
    dir: Option<PathBuf>,
    state: State,
    search: String,
    /// Whether that's being typed.
    searching: bool,
    ticked: HashSet<String>,
    /// The one ticked last, for ticking a row of them.
    last: Option<String>,
    naming: Option<Naming>,
    /// Whether that's for something that was just added.
    fresh: bool,
    held: Option<Held>,
    pictures: HashMap<String, Picture>,
    /// What goes in the file that's asked for.
    saving: Vec<String>,
    /// Files that are being read or saved.
    files: Vec<Receiver<Done>>,
    pub browse: Browse,
}

/// What's being dragged to the canvas, and how it looks there.
struct Held {
    ids: Vec<String>,
    size: egui::Vec2,
    texture: Option<egui::TextureHandle>,
}

struct Picture {
    /// Whether it's dark, and how many pixels a point has.
    look: (bool, f32),
    texture: Option<egui::TextureHandle>,
}

impl Library {
    pub fn forget_pictures(&mut self) {
        self.pictures.clear();
    }

    /// `dir` is where it's kept; `None` keeps nothing.
    pub fn new(dir: Option<PathBuf>) -> Self {
        Library {
            open: false,
            dir,
            state: State::Asleep,
            search: String::new(),
            searching: false,
            ticked: HashSet::new(),
            last: None,
            naming: None,
            fresh: false,
            held: None,
            pictures: HashMap::new(),
            saving: vec![],
            files: vec![],
            browse: Browse::default(),
        }
    }

    /// Whether something's being typed or dragged here. Esc takes the focus away before the app hears of it.
    pub fn busy(&self) -> bool {
        self.occupied() || self.open && self.searching
    }

    /// Whether something's being named or dragged here.
    pub fn occupied(&self) -> bool {
        self.open && (self.naming.is_some() || self.held.is_some())
    }

    pub fn stop_naming(&mut self) {
        self.naming = None;
    }

    /// Reads the files aside, as there can be a lot in them. Gives whether that's done.
    pub fn wake(&mut self, ctx: &Context) -> bool {
        if matches!(self.state, State::Asleep) {
            let dir = self.dir.clone();
            self.state = State::Coming(crate::ai::aside(ctx, move || Store::read(dir)));
        }
        if let State::Coming(c) = &self.state
            && let Ok(s) = c.try_recv()
        {
            self.state = State::Here(s);
        }
        matches!(self.state, State::Here(_))
    }

    /// What there is, for which this waits if it must.
    fn store(&mut self) -> &mut Store {
        let store = match std::mem::replace(&mut self.state, State::Asleep) {
            State::Here(s) => s,
            State::Coming(c) => c.recv().unwrap_or_else(|_| Store::read(self.dir.clone())),
            State::Asleep => Store::read(self.dir.clone()),
        };
        self.state = State::Here(store);
        let State::Here(s) = &mut self.state else { unreachable!("it's just been put there") };
        s
    }

    /// Everything in it, in the order it's shown.
    pub fn items(&mut self) -> Vec<Item> {
        let (public, own): (Vec<_>, Vec<_>) = self.store().items().cloned().partition(|i| i.published);
        own.into_iter().chain(public).collect()
    }

    /// Those that have a name, with their ids.
    pub fn named(&mut self) -> Vec<(String, String)> {
        self.items().into_iter().filter(|i| !i.name.trim().is_empty()).map(|i| (i.id, i.name)).collect()
    }

    /// The public libraries that were added.
    pub fn origins(&mut self) -> Vec<Origin> {
        self.store().shelves.iter().filter_map(|s| s.origin.clone()).collect()
    }

    /// Adds a public library, given its file.
    pub fn add_public(&mut self, mut origin: Origin, text: &str) -> Result<(), String> {
        let mut items = parse(text)?;
        if items.is_empty() {
            return Err(not_a_library());
        }
        name_all(&mut items, &[]);
        origin.added = now_ms();
        let store = self.store();
        let known: HashSet<String> = store.items().map(|i| i.id.clone()).collect();
        let before = names_of(store.items());
        keep_originals(&mut items, store.dir.as_deref());
        let new = names_of(&items);
        settle_files(&mut items, store.all_files(Some(&origin.source)));
        for i in &mut items {
            i.published = true;
            i.library = origin.name.clone();
            if known.contains(&i.id) {
                i.id = new_id();
            }
        }
        store.shelves.retain(|s| s.origin.as_ref().is_none_or(|o| o.source != origin.source));
        store.shelves.insert(1, Shelf { origin: Some(origin), items });
        let done = store.write(1).map_err(|e| e.to_string());
        if done.is_ok() {
            store.drop_originals(&before);
        } else {
            store.shelves.remove(1);
            store.drop_originals(&(&new - &before));
        }
        done
    }

    pub fn remove_public(&mut self, source: &str) -> std::io::Result<()> {
        let store = self.store();
        let Some(i) = store.shelves.iter().position(|s| s.origin.as_ref().is_some_and(|o| o.source == source)) else {
            return Ok(());
        };
        let removed: HashSet<String> = store.shelves[i].items.iter().map(|it| it.id.clone()).collect();
        let images = names_of(&store.shelves[i].items);
        let done = store.drop_shelf(i);
        if done.is_ok() {
            store.drop_originals(&images);
        }
        self.ticked.retain(|id| !removed.contains(id));
        self.pictures.retain(|id, _| !removed.contains(id));
        self.pictures.shrink_to_fit();
        done
    }

    /// Those that are ticked if this is one of them, in the order they're shown.
    fn with_ticked(&mut self, id: &str) -> Vec<String> {
        if !self.ticked.contains(id) {
            return vec![id.into()];
        }
        let all = self.items();
        all.into_iter().filter(|i| self.ticked.contains(&i.id)).map(|i| i.id).collect()
    }
}

/// Several things beside each other, in about as many rows as columns, with ids that don't clash.
fn arrange(items: &[&Item], existing_files: &Files) -> (Vec<Arc<Element>>, Files) {
    let columns = (items.len() as f64).sqrt().ceil() as usize;
    let sizes: Vec<Bounds> = items.iter().map(|i| i.bounds()).collect();
    let most = |all: &mut dyn Iterator<Item = usize>, side: fn(&Bounds) -> f64| all.map(|i| side(&sizes[i])).fold(0.0, f64::max);
    let widths: Vec<f64> = (0..columns).map(|c| most(&mut (c..items.len()).step_by(columns), Bounds::width)).collect();
    let mut out = vec![];
    let mut out_files = Files::new();
    let mut seen_files = existing_files.clone();
    let (mut x, mut y) = (0.0, 0.0);
    for (n, item) in items.iter().enumerate() {
        let (row, column) = (n / columns * columns, n % columns);
        let height = most(&mut (row..items.len().min(row + columns)), Bounds::height);
        if column == 0 {
            x = 0.0;
        }
        let d = sub([x + widths[column] / 2.0, y + height / 2.0], sizes[n].center());
        x += widths[column] + APART;
        if column == columns - 1 {
            y += height + APART;
        }
        let own = |id: &mut String| *id = format!("{n} {id}");
        let mut elements = Vec::with_capacity(item.elements.len());
        for e in item.elements.iter() {
            let mut e = (**e).clone();
            [e.x, e.y] = add([e.x, e.y], d);
            own(&mut e.id);
            e.group_ids.iter_mut().for_each(own);
            e.frame_id.iter_mut().chain(&mut e.container_id).for_each(own);
            e.bound_elements.iter_mut().flatten().for_each(|b| own(&mut b.id));
            [&mut e.start_binding, &mut e.end_binding].into_iter().flatten().for_each(|b| own(&mut b.element_id));
            elements.push(Arc::new(e));
        }
        let mut files = collect_files(&elements, &item.files);
        if !files.is_empty() {
            resolve_file_conflicts(&mut elements, &mut files, &seen_files);
            seen_files.extend(files.iter().map(|(k, v)| (k.clone(), v.clone())));
            out_files.extend(files);
        }
        out.extend(elements);
    }
    (out, out_files)
}

impl App {
    pub fn toggle_library(&mut self) {
        self.open_side((!self.library.open).then_some(Side::Library));
    }

    /// Keeps what's selected, and asks for its name.
    pub fn add_to_library(&mut self, ctx: &Context) {
        self.settle();
        let mut elements = self.ed.selection_scene().elements;
        if elements.is_empty() {
            return;
        }
        if elements.iter().any(|e| {
            e.kind == Kind::Image && e.file_id.as_ref().is_none_or(|id| !self.ed.scene.files.contains_key(id))
        }) {
            return self.say(ctx, t("app.bad_image", "That image can't be read"));
        }
        if elements.iter().any(|e| e.is_embed()) {
            let en = "Embeddable elements cannot be added to the library.";
            return self.say(ctx, t("errors.libraryElementTypeError.embeddable", en));
        }
        let ids: HashSet<String> = elements.iter().map(|e| e.id.clone()).collect();
        for e in &mut elements {
            // the frame it's in stays behind
            if e.frame_id.as_ref().is_some_and(|f| !ids.contains(f)) {
                Arc::make_mut(e).frame_id = None;
            }
        }
        let mut files = collect_files(&elements, &self.ed.scene.files);
        originals::distrust(&mut files);
        let store = self.library.store();
        let (name, library) = (String::new(), String::new());
        let mut item = Item { id: new_id(), name, elements: Arc::new(elements), files, published: false, library, created: now_ms() };
        name_all(std::slice::from_mut(&mut item), &store.shelves[0].items);
        if !item.files.is_empty() {
            keep_originals(std::slice::from_mut(&mut item), store.dir.as_deref());
            settle_files(std::slice::from_mut(&mut item), store.all_files(None));
        }
        let (id, name) = (item.id.clone(), item.name.clone());
        store.shelves[0].items.insert(0, item);
        if let Err(e) = store.write(0) {
            let item = store.shelves[0].items.remove(0);
            store.drop_originals(&names_of([&item]));
            return self.cant_change_library(ctx, "alerts.errorAddingToLibrary", "Couldn't add item to the library", &e);
        }
        if self.prefs.zen {
            // there's no panel to name it in
            return self.say(ctx, t("toast.addedToLibrary", "Added to library"));
        }
        self.open_side(Some(Side::Library));
        self.library.search.clear();
        self.library.naming = Some(Naming::new(id, name));
        self.library.fresh = true;
    }

    fn cant_change_library(&mut self, ctx: &Context, key: &str, english: &'static str, e: &std::io::Error) {
        self.say(ctx, visual(&format!("{}: {e}", plain(key, english))));
    }

    fn library_changed(&mut self, ctx: &Context, result: std::io::Result<()>) {
        if let Err(e) = result {
            let en = "Couldn't save library to storage. Please save your library to a file locally to make sure you don't lose changes.";
            self.cant_change_library(ctx, "errors.saveLibraryError", en, &e);
        }
    }

    fn name_item(&mut self, ctx: &Context, id: &str, name: String) {
        let store = self.library.store();
        let place = store.shelves.iter().position(|s| s.items.iter().any(|i| i.id == id));
        let Some(shelf) = place.filter(|_| !name.is_empty()) else { return };
        let Some(i) = store.shelves[shelf].items.iter_mut().find(|i| i.id == id && i.name != name) else { return };
        i.name = name;
        let result = store.write(shelf);
        self.library_changed(ctx, result);
    }

    /// Takes these out of the library.
    pub fn remove_items(&mut self, ctx: &Context, ids: &[String]) {
        let ids: HashSet<String> = ids.iter().cloned().collect();
        self.library.ticked.retain(|i| !ids.contains(i));
        self.library.pictures.retain(|i, _| !ids.contains(i));
        self.library.pictures.shrink_to_fit();
        let result = self.library.store().remove(&ids);
        self.library_changed(ctx, result);
    }

    pub fn reset_library(&mut self, ctx: &Context) {
        let all: Vec<String> = self.library.store().items().map(|i| i.id.clone()).collect();
        self.remove_items(ctx, &all);
    }

    /// Adds what's in a file to what the user keeps, except for what's there already.
    pub fn open_library(&mut self, ctx: &Context, path: &Path) {
        let large = path.metadata().is_ok_and(|m| m.len() > LARGE);
        let (path, dir) = (path.to_path_buf(), self.library.dir.clone());
        self.with_library_file(ctx, large, t("labels.libraryLoadingMessage", "Loading library…"), move || {
            let read = std::fs::read_to_string(&path).map_err(|e| e.to_string());
            let items = read.and_then(|t| parse(&t)).map(|mut items| {
                keep_originals(&mut items, dir.as_deref());
                items
            });
            Done::Read(path, items)
        });
    }

    /// Does this aside if it takes long, and says so meanwhile.
    fn with_library_file(&mut self, ctx: &Context, long: bool, message: &str, work: impl FnOnce() -> Done + Send + 'static) {
        if !long {
            return self.library_file_done(ctx, work());
        }
        // until something else is said
        self.toast = Some((message.into(), ctx.input(|i| i.time) + 3600.0));
        self.library.files.push(crate::ai::aside(ctx, work));
    }

    pub(crate) fn hear_library_files(&mut self, ctx: &Context) {
        let mut done = vec![];
        self.library.files.retain(|r| match r.try_recv() {
            Ok(d) => {
                done.push(d);
                false
            }
            Err(e) => e == std::sync::mpsc::TryRecvError::Empty,
        });
        done.into_iter().for_each(|d| self.library_file_done(ctx, d));
    }

    fn library_file_done(&mut self, ctx: &Context, done: Done) {
        match done {
            Done::Read(path, Err(e)) => self.say(ctx, cant_open(&file_name(&path), &e)),
            Done::Read(_, Ok(items)) => self.add_all_to_library(ctx, items),
            Done::Saved(path, _, Ok(e)) => {
                let mut text = fill("toast.fileSavedToFilename", "Saved {filename}", &[("filename", &file_name(&path))]);
                if e.images {
                    // the web app has no images in libraries
                    text += "\n";
                    text += t("app.library_images", "The images in this library only show in Excalidraw RS");
                }
                if e.missing {
                    text += "\n";
                    text += t("app.missing_image", MISSING);
                }
                let seconds = if e.images { 8.0 } else { 4.0 };
                self.toast = Some((text, ctx.input(|i| i.time) + seconds));
            }
            Done::Saved(path, ids, Err(e)) => {
                // for the next try
                self.toast = None;
                self.library.saving = ids;
                self.cant_save(Ask::SaveLibrary, &path, &e);
            }
        }
    }

    fn add_all_to_library(&mut self, ctx: &Context, mut items: Vec<Item>) {
        let store = self.library.store();
        let (before, images) = (names_of(store.items()), names_of(&items));
        items.retain(|i| store.items().all(|o| o.id != i.id && !same_item(o, i)));
        settle_files(&mut items, store.all_files(None));
        name_all(&mut items, &store.shelves[0].items);
        let new = items.len();
        store.shelves[0].items.splice(0..0, items);
        if let Err(e) = store.write(0) {
            store.shelves[0].items.drain(..new);
            store.drop_originals(&(&images - &before));
            return self.cant_change_library(ctx, "alerts.errorAddingToLibrary", "Couldn't add item to the library", &e);
        }
        store.drop_originals(&images);
        self.open_side(Some(Side::Library));
        self.say(ctx, t("toast.addedToLibrary", "Added to library"));
    }

    /// Asks where to save these, or everything if there are none.
    fn ask_to_save_library(&mut self, ids: Vec<String>) {
        self.library.saving = ids;
        self.ask = Some(Ask::SaveLibrary);
    }

    pub fn save_library(&mut self, ctx: &Context, path: &Path) {
        let ids = std::mem::take(&mut self.library.saving);
        let mut items = self.library.items();
        items.retain(|i| ids.is_empty() || ids.contains(&i.id));
        let long = !names_of(&items).is_empty();
        let (path, dir) = (path.to_path_buf(), self.library.dir.clone());
        self.with_library_file(ctx, long, t("app.saving_library", "Saving library…"), move || {
            let result = export(&path, &items, dir.as_deref());
            Done::Saved(path, ids, result)
        });
    }

    /// The middle of what the panel leaves of the canvas.
    fn seen_center(&self) -> Pt {
        let taken = if self.side_at_left() { self.canvas.left } else { 0.0 } - self.canvas.right;
        self.canvas.to_scene(self.canvas.rect.center() + vec2(taken / 2.0, 0.0))
    }

    /// Puts copies of these on the canvas, around `at`.
    pub fn insert_items(&mut self, ids: &[String], at: Pt) {
        self.settle();
        let store = self.library.store();
        let found: Vec<&Item> = ids.iter().filter_map(|i| store.get(i)).collect();
        let items: Vec<Item> = found.iter().filter_map(|i| i.whole(store.dir.as_deref())).collect();
        if items.len() < found.len() {
            self.toast = Some((t("app.missing_image", MISSING).into(), self.canvas.time + 6.0));
        }
        if items.is_empty() {
            return;
        }
        let (elements, files) = arrange(&items.iter().collect::<Vec<_>>(), &self.ed.scene.files);
        let scene = Scene { elements, files, ..Default::default() };
        self.ed.paste(&scene, at);
        let new = self.ed.selected.clone();
        self.ed.update_frames(&new, at);
        self.tool = Tool::Select;
    }

    // ----------------------------------------------------------------- panel

    pub fn library_panel(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let here = self.library.wake(&ctx);
        self.library.searching = false;
        if !here {
            paragraph(ui, "labels.libraryLoadingMessage", "Loading library…");
            return;
        }
        let items = self.library.items();
        let ids: HashSet<&str> = items.iter().map(|i| i.id.as_str()).collect();
        let known = |id: &String| ids.contains(id.as_str());
        self.library.ticked.retain(known);
        self.library.pictures.retain(|id, _| known(id));
        self.library.naming.take_if(|n| !known(&n.id));
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            if first_button(ui, t("labels.libraries", "Browse libraries"), vec2(ui.available_width(), 34.0)).clicked() {
                self.browse_libraries(&ctx);
            }
            ui.add_space(6.0);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    self.library_search(ui, ui.available_width() - 32.0);
                    let more = icon_button(ui, icons::MORE, t("buttons.menu", "Menu"), false, true, 28.0, "");
                    egui::Popup::menu(&more).show(|ui| self.library_menu(ui));
                });
                ui.add_space(4.0);
                if items.is_empty() && self.ed.selected.is_empty() {
                    ui.add_space(ui.available_height() * 0.3);
                    let color = accent(ui.visuals().dark_mode);
                    let weak = ui.visuals().weak_text_color();
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(t("library.noItems", "No items added yet...")).size(15.0).color(color));
                        ui.add_space(4.0);
                        let en = "Select an item on canvas to add it here, or install a library from the public repository, below.";
                        wrapped(ui, plain("library.hint_emptyLibrary", en), |t| t.color(weak));
                    });
                    return;
                }
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.library_items(ui, &items));
            });
        });
        self.drag_items(&ctx);
    }

    fn library_menu(&mut self, ui: &mut Ui) {
        ui.set_width(250.0);
        if item(ui, t("buttons.load", "Open"), "") {
            self.ask = Some(Ask::OpenLibrary);
        }
        let empty = self.library.store().items().next().is_none();
        let ticked: Vec<String> = self.library.items().into_iter().map(|i| i.id).filter(|i| self.library.ticked.contains(i)).collect();
        ui.add_enabled_ui(!empty, |ui| {
            if !ticked.is_empty() {
                let count = ticked.len().to_string();
                if item(ui, &fill("app.export_ticked", "Export {count}...", &[("count", &count)]), "") {
                    self.ask_to_save_library(ticked.clone());
                }
                if danger_item(ui, t("confirmDialog.removeItemsFromLib", "Remove selected items from library")) {
                    self.dialog = Some(Dialog::RemoveItems(ticked));
                }
                return;
            }
            if item(ui, t("app.export_library", "Export library"), "") {
                self.ask_to_save_library(vec![]);
            }
            if danger_item(ui, t("buttons.resetLibrary", "Reset library")) {
                self.dialog = Some(Dialog::ResetLibrary);
            }
        });
    }

    fn library_search(&mut self, ui: &mut Ui, width: f32) {
        let hint = t("library.search.inputPlaceholder", "Search library");
        let edit = search_box(ui, &mut self.library.search, hint, width);
        self.library.searching = edit.has_focus();
        if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.library.search.clear();
        }
    }

    fn library_items(&mut self, ui: &mut Ui, items: &[Item]) {
        let color = accent(ui.visuals().dark_mode);
        let heading = |ui: &mut Ui, text: &str| {
            ui.label(RichText::new(text).size(12.0).color(color));
        };
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        let started = Instant::now();
        let wanted = self.library.search.trim().to_lowercase();
        if !wanted.is_empty() {
            let found: Vec<&Item> = items.iter().filter(|i| format!("{} {}", i.name, i.library).to_lowercase().contains(&wanted)).collect();
            heading(ui, t("library.search.heading", "Library matches"));
            if found.is_empty() {
                paragraph(ui, "library.search.noResults", "No matching items found...");
                if ui.button(t("library.search.clearSearch", "Clear search")).clicked() {
                    self.library.search.clear();
                }
            }
            return self.library_grid(ui, &found, false, &started);
        }
        let (public, own): (Vec<&Item>, Vec<&Item>) = items.iter().partition(|i| i.published);
        heading(ui, t("labels.personalLib", "Personal Library"));
        self.library_grid(ui, &own, true, &started);
        if !public.is_empty() {
            ui.add_space(4.0);
            heading(ui, t("labels.excalidrawLib", "Excalidraw Library"));
            self.library_grid(ui, &public, false, &started);
        }
    }

    /// Rows of things, with a place to add to them in front if `more`.
    fn library_grid(&mut self, ui: &mut Ui, items: &[&Item], more: bool, started: &Instant) {
        let gap = ui.spacing().item_spacing.x;
        // the scroll bar is over what's at the right
        let width = ((ui.available_width() - 6.0 - gap * (COLUMNS - 1) as f32) / COLUMNS as f32).floor();
        let cells: Vec<Option<&Item>> = more.then_some(None).into_iter().chain(items.iter().map(|i| Some(*i))).collect();
        for row in cells.chunks(COLUMNS) {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), width + NAME), Sense::hover());
            let naming = self.library.naming.as_ref().is_some_and(|n| row.iter().flatten().any(|i| i.id == n.id));
            if !ui.is_rect_visible(r) && !naming && self.library.held.is_none() {
                continue;
            }
            for (n, cell) in row.iter().enumerate() {
                let at = pos2(r.left() + n as f32 * (width + gap), r.top());
                let tile = Rect::from_min_size(at, vec2(width, width));
                match cell {
                    Some(i) => self.library_item(ui, i, tile, started),
                    None => self.library_plus(ui, tile),
                }
            }
        }
    }

    /// Where what's selected on the canvas is added.
    fn library_plus(&mut self, ui: &mut Ui, r: Rect) {
        let any = !self.ed.selected.is_empty();
        let resp = ui.interact(r, ui.scope_id().with("add"), if any { Sense::click() } else { Sense::hover() });
        let name = t("labels.addToLibrary", "Add to library");
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, any, name));
        let v = ui.visuals();
        let color = if any { accent(v.dark_mode) } else { v.weak_text_color().gamma_multiply(0.6) };
        if any && (resp.hovered() || resp.has_focus()) {
            ui.painter().rect_filled(r, 8.0, v.widgets.inactive.bg_fill);
        }
        let e = r.shrink(1.0);
        let corners = [e.left_top(), e.right_top(), e.right_bottom(), e.left_bottom(), e.left_top()];
        ui.painter().extend(egui::Shape::dashed_line(&corners, Stroke::new(1.0, color), 5.0, 4.0));
        icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(26.0, 26.0)), icons::PLUS, color, 1.4);
        let hint = t("library.hint_emptyPrivateLibrary", "Select an item on canvas to add it here.");
        if resp.on_hover_text(if any { name } else { hint }).clicked() {
            let ctx = ui.ctx().clone();
            self.add_to_library(&ctx);
        }
    }

    fn library_item(&mut self, ui: &mut Ui, i: &Item, r: Rect, started: &Instant) {
        let ctx = ui.ctx().clone();
        let id = ui.scope_id().with(&i.id);
        let resp = ui.interact(r, id, Sense::click_and_drag());
        let ticked = self.library.ticked.contains(&i.id);
        let shown = visual(&i.name);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, ticked, &shown));
        let place = Rect::from_min_size(r.left_bottom(), vec2(r.width(), NAME));
        let typing = self.library.naming.as_ref().is_some_and(|n| n.id == i.id);
        if typing && self.library.naming.as_ref().is_some_and(|n| n.fresh) {
            ui.scroll_to_rect(r.union(place).expand(8.0), None);
        }

        let v = ui.visuals().clone();
        let round = CornerRadius::same(8);
        if ticked {
            ui.painter().rect_filled(r, round, v.widgets.active.bg_fill);
        }
        self.show_item(ui, i, r.shrink(7.0), started);
        let lit = ticked || resp.hovered() || resp.has_focus() || typing;
        let line = if lit { Stroke::new(1.5, accent(v.dark_mode)) } else { v.window_stroke };
        ui.painter().rect_stroke(r, round, line, StrokeKind::Inside);

        // the tick
        let square = Rect::from_min_size(pos2(r.right() - 21.0, r.top() + 4.0), vec2(17.0, 17.0));
        let near = ctx.pointer_latest_pos().is_some_and(|p| r.contains(p)) && self.library.held.is_none();
        let tick = ui.interact(square, id.with("tick"), Sense::click());
        tick.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, ticked, &shown));
        if ticked {
            ui.painter().rect_filled(square, 4.0, accent(v.dark_mode));
            icons::paint(ui.painter(), square.shrink(2.5), icons::TICK, v.panel_fill, 1.8);
        } else if near || tick.has_focus() {
            ui.painter().rect(square, 4.0, v.panel_fill, Stroke::new(1.0, accent(v.dark_mode)), StrokeKind::Inside);
        }
        if tick.clicked() {
            self.tick(&i.id, ctx.input(|i| i.modifiers.shift));
        }

        // the name
        if typing {
            self.show_naming(ui, i, place);
        } else {
            let label = ui.interact(place, id.with("name"), Sense::click());
            let mut name = egui::text::LayoutJob::simple_singleline(shown.clone(), FontId::proportional(11.5), v.text_color());
            name.wrap = egui::text::TextWrapping::truncate_at_width(place.width());
            let name = ui.painter().layout_job(name);
            ui.painter().galley(Align2::CENTER_CENTER.anchor_size(place.center(), name.size()).min, name, v.text_color());
            if label.double_clicked() {
                self.rename_item(i);
            }
            let about = t("app.rename_about", "Double-click to rename it");
            label.context_menu(|ui| self.item_menu(ui, i));
            if self.library.held.is_none() {
                label.on_hover_text(format!("{shown}\n{about}"));
            }
        }

        resp.context_menu(|ui| self.item_menu(ui, i));
        if resp.clicked() {
            let ids = self.library.with_ticked(&i.id);
            self.insert_items(&ids, self.seen_center());
        }
        if resp.drag_started_by(egui::PointerButton::Primary) {
            let ids = self.library.with_ticked(&i.id);
            self.library.naming = None;
            self.hold_items(&ctx, ids);
        }
        if resp.drag_stopped_by(egui::PointerButton::Primary)
            && let Some(h) = self.library.held.take()
            && let Some(p) = ctx.pointer_latest_pos().filter(|p| self.is_over_canvas(&ctx, *p))
        {
            self.insert_items(&h.ids, self.canvas.to_scene(p));
        }
        if self.library.held.is_none() {
            resp.on_hover_text(if i.library.is_empty() { shown } else { format!("{shown}\n{}", visual(&i.library)) });
        }
    }

    fn rename_item(&mut self, i: &Item) {
        self.library.naming = Some(Naming::new(i.id.clone(), i.name.clone()));
        self.library.fresh = false;
    }

    fn item_menu(&mut self, ui: &mut Ui, i: &Item) {
        ui.set_width(180.0);
        if item(ui, t("app.add_to_drawing", "Add to drawing"), "") {
            let ids = self.library.with_ticked(&i.id);
            self.insert_items(&ids, self.seen_center());
        }
        if item(ui, t("app.rename", "Rename"), "") {
            self.rename_item(i);
        }
        let ids = self.library.with_ticked(&i.id);
        let several = fill("app.export_ticked", "Export {count}...", &[("count", &ids.len().to_string())]);
        if item(ui, if ids.len() > 1 { &several } else { t("exportDialog.excalidrawplus_button", "Export") }, "") {
            self.ask_to_save_library(ids);
        }
        if danger_item(ui, t("labels.delete", "Delete")) {
            self.dialog = Some(Dialog::RemoveItems(self.library.with_ticked(&i.id)));
        }
    }

    /// Ticks one, or with Shift all from the one before it to this one.
    fn tick(&mut self, id: &str, shift: bool) {
        let l = &mut self.library;
        if l.ticked.remove(id) {
            l.last = None;
            return;
        }
        let all: Vec<String> = l.items().into_iter().map(|i| i.id).collect();
        let place = |id: &str| all.iter().position(|i| i == id);
        if let Some((a, b)) = l.last.as_deref().filter(|_| shift).and_then(place).zip(place(id)) {
            l.ticked.extend(all[a.min(b)..=a.max(b)].iter().cloned());
        }
        l.ticked.insert(id.into());
        l.last = Some(id.into());
    }

    fn show_naming(&mut self, ui: &mut Ui, i: &Item, r: Rect) {
        let Some(n) = &mut self.library.naming else { return };
        // it can be a bit wider than what it's for
        let done = n.show(ui, r.expand2(vec2(3.0, 0.0)), 11.5);
        if self.library.fresh && done.is_none() {
            let hint = egui::Area::new(egui::Id::unique("name hint")).order(egui::Order::Tooltip).interactable(false);
            hint.fixed_pos(r.left_bottom() + vec2(0.0, 6.0)).constrain(true).show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    let text = t("app.name_hint", "Type a name, then press Enter");
                    ui.add(egui::Label::new(RichText::new(text).size(12.0)).extend());
                });
            });
        }
        if let Some(name) = done {
            self.library.naming = None;
            if let Some(name) = name {
                let ctx = ui.ctx().clone();
                self.name_item(&ctx, &i.id, name);
            }
        }
    }

    fn show_item(&mut self, ui: &Ui, i: &Item, r: Rect, started: &Instant) {
        let ctx = ui.ctx();
        let look = (self.prefs.dark, ctx.pixels_per_point());
        if self.library.pictures.get(&i.id).is_none_or(|p| p.look != look) {
            // not all of them at once
            if started.elapsed().as_millis() > 10 {
                ctx.request_repaint();
            } else {
                let texture = self.draw_items(ctx, &i.elements, &i.files, r.width() as f64, 4.0);
                if self.library.pictures.len() >= crate::sheets::LISTED {
                    self.library.forget_pictures();
                }
                self.library.pictures.insert(i.id.clone(), Picture { look, texture });
            }
        }
        if let Some(p) = self.library.pictures.get(&i.id).and_then(|p| p.texture.as_ref()) {
            let size = p.resolution_vec2() / look.1;
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(p.id(), Rect::from_center_size(r.center(), size), whole, Color32::WHITE);
        }
    }

    /// A picture that fits in a square, `side` points wide. Small things aren't made larger than `most` times.
    fn draw_items(&self, ctx: &Context, elements: &[Arc<Element>], files: &Files, side: f64, most: f64) -> Option<egui::TextureHandle> {
        let images = raster::Images::default();
        let cx = raster::Context { dark: self.prefs.dark, canvas: self.ed.scene.background(), files, images: &images };
        let b = raster::drawn_bounds(elements, &cx);
        let fits = (side / b.width().max(b.height()).max(1.0)).min(most);
        let pm = raster::render_scene(elements, b, fits * ctx.pixels_per_point() as f64, None, &cx)?;
        let image = egui::ColorImage::from_rgba_premultiplied([pm.width() as usize, pm.height() as usize], pm.data());
        Some(ctx.load_texture("library item", image, egui::TextureOptions::LINEAR))
    }

    fn hold_items(&mut self, ctx: &Context, ids: Vec<String>) {
        let store = self.library.store();
        let items: Vec<&Item> = ids.iter().filter_map(|i| store.get(i)).collect();
        let (elements, files) = arrange(&items, &Files::new());
        let b = elements.iter().fold(Bounds::EMPTY, |b, e| b.union(shape::scene_bounds(e)));
        let zoom = self.canvas.zoom;
        let side = (b.width().max(b.height()) * zoom).min(1200.0);
        let texture = self.draw_items(ctx, &elements, &files, side, zoom);
        let size = vec2((b.width() * zoom) as f32, (b.height() * zoom) as f32);
        self.library.held = Some(Held { ids, size, texture });
    }

    fn is_over_canvas(&self, ctx: &Context, p: egui::Pos2) -> bool {
        self.canvas.rect.contains(p) && ctx.layer_id_at(p).is_none_or(|l| l.order == egui::Order::Background)
    }

    /// Shows what's being dragged under the mouse, as large as it will be.
    fn drag_items(&mut self, ctx: &Context) {
        let Some(h) = &self.library.held else { return };
        if ctx.input(|i| i.key_pressed(Key::Escape) || !i.pointer.any_down()) {
            ctx.stop_dragging();
            self.library.held = None;
            return;
        }
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        let Some(p) = ctx.pointer_latest_pos() else { return };
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("held item")));
        if let Some(texture) = &h.texture {
            // small while it's still over the panel
            let small = if self.is_over_canvas(ctx, p) { 1.0 } else { (60.0 / h.size.max_elem()).min(1.0) };
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            let faint = Color32::WHITE.gamma_multiply(0.8);
            painter.image(texture.id(), Rect::from_center_size(p, h.size * small), whole, faint);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(id: &str, x: f64, y: f64) -> Value {
        json!({ "id": id, "type": "rectangle", "x": x, "y": y, "width": 100, "height": 60 })
    }

    fn folder() -> PathBuf {
        std::env::temp_dir().join(format!("excalidraw-rs-library-{}", new_id()))
    }

    #[test]
    fn both_versions_are_read() {
        let old = json!({ "type": "excalidrawlib", "version": 1, "library": [
            [shape("a", 0.0, 0.0), { "id": "t", "type": "text", "x": 0, "y": 0, "width": 50, "height": 20, "text": " \n Web server\nb" }],
            [{ "id": "d", "type": "draw", "x": 0, "y": 0, "width": 9, "height": 9, "strokeWidth": "3", "points": [[0, 0], [9, 9]] }], [], ["bad"] ] });
        let mut items = parse(&format!("\u{feff}{old}")).unwrap();
        assert_eq!(items.len(), 2, "what has nothing in it is left out");
        assert_eq!(items[1].elements[0].kind, Kind::Line, "what lines were once called");
        assert_eq!(items[1].elements[0].stroke_width, 3.0);
        name_all(&mut items, &[]);
        assert_eq!((items[0].name.as_str(), items[1].name.as_str()), ("Web server", "Item 1"));

        let new = json!({ "type": "excalidrawlib", "version": 2, "libraryItems": [
            { "id": "x", "status": "published", "created": 5, "name": " Cloud ", "elements": [shape("a", 0.0, 0.0)] },
            { "id": "x", "status": "unpublished", "elements": [shape("b", 0.0, 0.0)] } ] });
        let items = parse(&new.to_string()).unwrap();
        assert_eq!((items[0].id.as_str(), items[0].name.as_str(), items[0].published, items[0].created), ("x", "Cloud", true, 5));
        assert!(items[1].id != "x" && !items[1].published);
        let again = parse(&to_file(items.iter()).to_string()).unwrap();
        assert!(again.iter().zip(&items).all(|(a, b)| a.id == b.id && a.name == b.name && a.published == b.published));
        for bad in ["", "{}", "[]", r#"{"type":"excalidraw","libraryItems":[]}"#, r#"{"type":"excalidrawlib"}"#] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_lowest_free_number_is_taken() {
        let item = |name: &str, published: bool| Item { id: new_id(), name: name.into(), published, ..Default::default() };
        let names = |items: &[Item]| items.iter().map(|i| i.name.clone()).collect::<Vec<_>>();
        let kept = [item("Item 2", false), item("Cloud", false), item("Item 1", true), item("Item 3", true), item("Jira", true)];
        // the published ones don't count, and neither do those with other names
        let mut new = [item("", false), item("", false), item("Item 4", false), item("", false), item("", true)];
        name_all(&mut new, &kept);
        assert_eq!(names(&new), ["Item 1", "Item 3", "Item 4", "Item 5", "Item 2"]);
    }

    #[test]
    fn several_are_put_beside_each_other() {
        let one = |s: Vec<Value>| read_items(&mut json!({ "type": "excalidrawlib", "library": [s] })).unwrap().remove(0);
        let items = [one(vec![shape("a", 500.0, 500.0)]), one(vec![shape("a", -90.0, 0.0), shape("b", 60.0, 0.0)]), one(vec![shape("a", 7.0, 7.0)])];
        let all = arrange(&items.iter().collect::<Vec<_>>(), &Files::new()).0;
        let ids: HashSet<_> = all.iter().map(|e| e.id.clone()).collect();
        assert_eq!(ids.len(), 4);
        let at: Vec<_> = all.iter().map(|e| (e.x, e.y)).collect();
        // two columns, the second one as wide as what's in it
        assert_eq!(at, [(0.0, 0.0), (150.0, 0.0), (300.0, 0.0), (0.0, 110.0)]);
    }

    #[test]
    fn libraries_are_kept_in_files() {
        let dir = folder();
        let file = |n: &str| json!({ "type": "excalidrawlib", "library": [[shape("a", 0.0, 0.0)], [shape(n, 0.0, 9.0)]] }).to_string();
        let origin = |s: &str| Origin { source: s.into(), name: "Clouds".into(), authors: "Ann".into(), added: 0 };
        let mut l = Library::new(Some(dir.clone()));
        l.add_public(origin("ann/clouds.excalidrawlib"), &file("b")).unwrap();
        l.add_public(origin("../bo/../x y.excalidrawlib"), &file("c")).unwrap();
        assert!(l.add_public(origin("bad/bad.excalidrawlib"), "nothing").is_err());
        // adding it again doesn't double it
        l.add_public(origin("ann/clouds.excalidrawlib"), &file("b")).unwrap();
        let names: HashSet<_> = dir.read_dir().unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        assert_eq!(names, ["from-ann+clouds.excalidrawlib", "from-+++bo++++x+y.excalidrawlib"].map(String::from).into());

        let mut again = Library::new(Some(dir.clone()));
        assert_eq!(again.items().len(), 4);
        assert!(again.items().iter().all(|i| i.published && i.library == "Clouds" && i.name.starts_with("Item ")));
        assert_eq!(again.origins(), l.origins());
        // the last of its items takes the file along
        let ids = again.store().shelves[1].items.iter().map(|i| i.id.clone()).collect();
        again.store().remove(&ids).unwrap();
        again.remove_public("../bo/../x y.excalidrawlib").unwrap();
        assert_eq!((again.items().len(), dir.read_dir().unwrap().count()), (0, 0));

        // one that's damaged is put aside, not written over
        std::fs::write(dir.join("personal.excalidrawlib"), "{ half").unwrap();
        let mut again = Library::new(Some(dir.clone()));
        assert!(again.items().is_empty() && !dir.join("personal.excalidrawlib").exists());
        assert_eq!(dir.read_dir().unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn images_in_libraries_are_kept_and_isolated() {
        let png_bytes = |rgb: [u8; 3]| -> Vec<u8> {
            let mut buf = std::io::Cursor::new(vec![]);
            image::RgbaImage::from_pixel(2, 2, image::Rgba([rgb[0], rgb[1], rgb[2], 255]))
                .write_to(&mut buf, image::ImageFormat::Png)
                .unwrap();
            buf.into_inner()
        };
        let red = FileData::from_bytes("image/png", &png_bytes([220, 30, 30]));
        let blue = FileData::from_bytes("image/png", &png_bytes([30, 30, 220]));
        let image_el = |id: &str, file_id: &str| {
            json!({ "id": id, "type": "image", "x": 0, "y": 0, "width": 40, "height": 40, "fileId": file_id })
        };
        let lib = json!({
            "type": "excalidrawlib",
            "version": 2,
            "libraryItems": [
                { "id": "img1", "status": "unpublished", "name": "Red", "elements": [image_el("e1", "f-red")] },
                { "id": "box1", "status": "unpublished", "name": "Box", "elements": [shape("s1", 0.0, 0.0)] },
            ],
            "files": {
                "f-red": { "id": "f-red", "mimeType": "image/png", "dataURL": red.data_url, "created": 1 },
                "f-unused": { "id": "f-unused", "mimeType": "image/png", "dataURL": blue.data_url, "created": 2 },
            }
        });
        let items = parse(&lib.to_string()).unwrap();
        assert_eq!(items[0].files.len(), 1);
        assert!(items[0].files.contains_key("f-red") && !items[0].files.contains_key("f-unused"));
        assert!(items[1].files.is_empty());

        // Libraries without images omit the top-level files key.
        assert!(to_file(std::iter::once(&items[1])).get("files").is_none());
        let saved = to_file(items.iter());
        assert!(saved["files"]["f-red"]["dataURL"].as_str() == Some(&red.data_url));
        assert!(saved["files"].get("f-unused").is_none());

        // Storage persists files and drops them when the referencing item is removed.
        let dir = folder();
        let mut store = Store::read(Some(dir.clone()));
        store.shelves[0].items = items.clone();
        store.write(0).unwrap();
        let reloaded = Store::read(Some(dir.clone()));
        assert!(reloaded.get("img1").unwrap().files.contains_key("f-red"));
        let mut store = reloaded;
        store.remove(&HashSet::from(["img1".into()])).unwrap();
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("personal.excalidrawlib")).unwrap()).unwrap();
        assert!(raw.get("files").is_none());
        std::fs::remove_dir_all(&dir).unwrap();

        // Conflicting fileIds with different payloads are remapped cleanly by arrange().
        let mut blue_item = items[0].clone();
        blue_item.id = "img2".into();
        blue_item.files = Files::from([("f-red".into(), Arc::new(blue.clone()))]);
        let (els, merged) = arrange(&[&items[0], &blue_item], &Files::new());
        assert_eq!(merged.len(), 2);
        let f1 = els[0].file_id.as_ref().unwrap();
        let f2 = els[1].file_id.as_ref().unwrap();
        assert_ne!(f1, f2);
        assert_eq!(merged[f1].data_url, red.data_url);
        assert_eq!(merged[f2].data_url, blue.data_url);

        // Identical image payloads under different keys share a single Arc inside Store.
        let dup_lib = json!({
            "type": "excalidrawlib",
            "version": 2,
            "libraryItems": [
                { "id": "d1", "status": "unpublished", "name": "R1", "elements": [image_el("a", "k1")] },
                { "id": "d2", "status": "unpublished", "name": "R2", "elements": [image_el("b", "k2")] },
            ],
            "files": {
                "k1": { "id": "k1", "mimeType": "image/png", "dataURL": red.data_url, "created": 1 },
                "k2": { "id": "k2", "mimeType": "image/png", "dataURL": red.data_url, "created": 2 },
            }
        });
        let dup_dir = folder();
        std::fs::create_dir_all(&dup_dir).unwrap();
        std::fs::write(dup_dir.join("personal.excalidrawlib"), dup_lib.to_string()).unwrap();
        let dup_store = Store::read(Some(dup_dir.clone()));
        assert!(Arc::ptr_eq(&dup_store.get("d1").unwrap().files["k1"], &dup_store.get("d2").unwrap().files["k2"]));
        // In a file each has the id it's under, which the web app goes by.
        let written = to_file(dup_store.items());
        assert!(["k1", "k2"].iter().all(|k| written["files"][k]["id"] == *k));
        let (els, merged) = arrange(&[&items[0], &blue_item], &Files::new());
        let drawing = Scene { elements: els, files: merged, ..Default::default() }.to_file();
        let drawing: Value = serde_json::from_str(&drawing).unwrap();
        assert!(drawing["files"].as_object().unwrap().iter().all(|(k, f)| f["id"] == *k));
        std::fs::remove_dir_all(&dup_dir).unwrap();
    }

    /// Reads all the public libraries, if they've been downloaded to a folder.
    #[test]
    fn public_libraries_are_read() {
        let Some(dir) = std::env::var_os("EXCALIDRAW_LIBRARIES") else { return };
        for f in Path::new(&dir).read_dir().unwrap().flatten() {
            let text = std::fs::read_to_string(f.path()).unwrap();
            let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default();
            let raw = v["libraryItems"].as_array().or_else(|| v["library"].as_array()).map_or(0, Vec::len);
            match parse(&text) {
                Ok(items) if items.len() == raw => {}
                Ok(items) => println!("{}: {} of {raw}", f.path().display(), items.len()),
                Err(e) => println!("{}: {e}", f.path().display()),
            }
        }
    }
}
