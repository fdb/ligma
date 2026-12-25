//! The app's state, and everything that can be done to it by name: menus,
//! shortcuts and buttons all go through [`run`].

use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use ligma_editor::Engine;
use ligma_render::typeset::{BundledFonts, DEFAULT_FAMILY};
use ligma_formats::pdf_export::{Resources, export_pdf};
use ligma_formats::pdf_import::PdfFile;
use ligma_formats::raster::{Assets, export_jpg, export_png, overview};
use ligma_render::tree::artboards;
use ligma_render::svg_import::Skipped;
use ligma_render::{ExportFormat, NodeKind};
use rune_kit::Hsv;
use rune::print::{PageOrientation, PaperSize, PrintOptions, PrintOutcome, print_pdf};
use rune::{Cursor, FileDialogOptions, PopupItem, PopupMenuRequest, TextEdit, Tx};

use crate::clipboard;
use crate::cloud::{self, Cloud};
use crate::disk::{self, OnDisk};
use crate::file::{self, Backup};
use crate::painter::{DrawCache, EngineMeasure, Measure};
use crate::typing::Typing;
use crate::pages::{self, Question};
use crate::{menus, windows};

pub struct State {
    pub engine: Engine,
    pub cache: Rc<RefCell<DrawCache>>,
    pub families: Vec<String>,

    pub path: Option<PathBuf>,
    /// What is known about that file.
    pub disk: Option<OnDisk>,
    /// The document generation on disk; anything newer is unsaved.
    pub saved: u32,
    pub backup: Option<Backup>,
    pub backed_up: u32,
    /// The backup this document was recovered from, until it is safe again.
    pub recovered: Option<PathBuf>,

    /// The canvas's place in the window: x, y, width, height.
    pub canvas: [f32; 4],
    pub press: Press,
    /// The tool to return to when the space bar comes up.
    pub space: Option<&'static str>,
    pub pointer: (f64, f64),
    pub cursor: Cursor,

    pub typing: Option<Typing>,
    pub field: Option<Field>,
    pub picker: Option<Picker>,
    /// The value each layer had when a number's label was pressed, and
    /// whether the drag has changed them.
    pub scrub: (Vec<f64>, bool),
    /// Whether the corners show one radius each.
    pub corners: bool,
    /// The digit typed last to set the opacity, and when.
    pub digit: Option<(u32, Instant)>,
    /// The layer that a range of rows is selected from.
    pub range_from: Option<u32>,
    pub expanded: HashSet<u32>,
    pub revealed: Vec<u32>,
    pub renaming: Option<u32>,
    pub layer_drag: Option<LayerDrag>,
    pub prompt: Option<Prompt>,
    pub notice: Option<String>,
    /// Files whose pages the user still has to choose, one after the other.
    pub pages: VecDeque<Question>,
    /// What this window put on the clipboard last, or pasted from it.
    pub copied: Option<String>,
    /// Where recent documents are kept, if they are.
    pub data: Option<PathBuf>,
    /// An open menu, where the system has none of its own.
    pub popup: Option<PopupMenuRequest>,
    /// This window among the others. Snapshots have none.
    pub window: Option<windows::Window>,
    pub cloud: Cloud,
}

/// What a press on the canvas is doing.
#[derive(Clone, Copy, PartialEq)]
pub enum Press {
    None,
    Engine,
    Pan { x: f64, y: f64 },
    /// Aiming a gradient by its handle; true once it moved.
    Aim(bool),
    /// Selecting text.
    Text,
}

/// The one input being edited in the panels. What was typed is applied when
/// it is left, whichever way that happens.
pub struct Field {
    pub key: String,
    pub edit: TextEdit,
    pub was: String,
    pub commit: Commit,
}

pub type Commit = Rc<dyn Fn(&mut State, &str)>;

pub struct Picker {
    pub ids: Rc<[u32]>,
    /// What is colored: `fills`, `strokes`, `shadows`, or `span` for the
    /// selected characters.
    pub kind: &'static str,
    pub index: usize,
    /// The gradient stop being edited, or the flat color.
    pub stop: Option<usize>,
    pub hsv: Hsv,
    /// Whether a drag in the picker has started its undo step.
    pub live: bool,
}

pub struct LayerDrag {
    pub ids: Vec<u32>,
    pub moved: bool,
    pub over: Option<(u32, Zone)>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Zone {
    Above,
    Below,
    Into,
}

/// The question about unsaved changes, and what follows the answer.
#[derive(Clone, PartialEq, Debug)]
pub struct Prompt(pub Next);

#[derive(Clone, PartialEq, Debug)]
pub enum Next {
    Close,
    Quit,
}

/// The extension of the app's own documents.
pub const DOCUMENT: &str = "ligma";

/// The extensions of files that can be placed in a document.
pub const ARTWORK: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "svg", "pdf", "ai"];

/// How large a picture is at most when it is placed among other layers.
pub const PLACED_SIZE: f64 = 400.0;

/// The longest side of the picture inside a document, in pixels.
const PREVIEW_SIZE: f64 = 1024.0;

pub fn is_document(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(DOCUMENT))
}

/// Whether the app can open a file, going by its name.
pub fn can_open(path: &Path) -> bool {
    is_document(path) || path.extension().is_some_and(|e| ARTWORK.iter().any(|a| e.eq_ignore_ascii_case(a)))
}

fn new_engine(cache: &Rc<RefCell<DrawCache>>) -> Engine {
    let mut engine = Engine::new();
    engine.set_measure(Box::new(EngineMeasure(cache.clone())));
    engine
}

impl State {
    pub fn new() -> State {
        let cache = Rc::new(RefCell::new(DrawCache::new(Box::new(BundledFonts))));
        let engine = new_engine(&cache);
        let saved = engine.doc_generation();
        State {
            engine,
            cache,
            families: vec![DEFAULT_FAMILY.to_string()],
            path: None,
            disk: None,
            saved,
            backup: None,
            backed_up: saved,
            recovered: None,
            canvas: [240.0, 44.0, 800.0, 700.0],
            press: Press::None,
            space: None,
            pointer: (0.0, 0.0),
            cursor: Cursor::Default,
            typing: None,
            field: None,
            picker: None,
            scrub: (Vec::new(), false),
            corners: false,
            digit: None,
            range_from: None,
            expanded: HashSet::new(),
            revealed: Vec::new(),
            renaming: None,
            layer_drag: None,
            prompt: None,
            notice: None,
            pages: VecDeque::new(),
            copied: None,
            data: None,
            popup: None,
            window: None,
            cloud: Cloud::new(),
        }
    }

    /// Whether a question or a wait covers the window.
    pub fn modal(&self) -> bool {
        self.prompt.is_some() || !self.pages.is_empty() || self.cloud.modal()
    }

    /// Whether there are changes that aren't on disk, or in the cloud for a
    /// cloud file.
    pub fn dirty(&self) -> bool {
        self.engine.doc_generation() != self.saved
    }

    pub fn title(&self) -> String {
        match &self.cloud.open {
            Some(file) => file.name().to_string(),
            None => self.path.as_deref().map_or_else(|| "Untitled".to_string(), file::name),
        }
    }

    /// The canvas size in points.
    pub fn view(&self) -> (f64, f64) {
        (f64::from(self.canvas[2]), f64::from(self.canvas[3]))
    }

    /// Applies what is being typed anywhere, so that what follows sees the
    /// document as the user does.
    pub fn settle(&mut self) {
        self.commit_field();
        self.end_typing();
        self.end_picking();
    }

    pub fn commit_field(&mut self) {
        let Some(f) = self.field.take() else { return };
        self.renaming = None;
        if f.edit.text != f.was {
            (f.commit)(self, &f.edit.text);
        }
    }

    pub fn end_picking(&mut self) {
        if let Some(p) = self.picker.take()
            && p.live
        {
            self.engine.commit_edit();
        }
    }

    fn reset(&mut self) {
        self.disk = None;
        self.typing = None;
        self.field = None;
        self.picker = None;
        self.press = Press::None;
        self.layer_drag = None;
        self.renaming = None;
        self.revealed.clear();
        self.expanded.clear();
        self.notice = None;
        self.pages.clear();
        self.cache.borrow_mut().images.clear();
    }

    /// Starts an empty document.
    pub fn clear(&mut self) {
        cloud::detach(self);
        self.reset();
        self.engine = new_engine(&self.cache);
        self.path = None;
        self.saved = self.engine.doc_generation();
        self.forget_backups();
    }

    /// Shows a document that was read. It has no file yet.
    pub fn load(&mut self, doc: file::Loaded) -> Result<(), String> {
        let mut engine = new_engine(&self.cache);
        if !engine.load_json(&doc.json) {
            return Err("This file was made by a newer version of Ligma. Update the app to open it.".into());
        }
        cloud::detach(self);
        self.reset();
        self.engine = engine;
        for (key, bytes) in doc.assets {
            self.cache.borrow_mut().images.insert(key, bytes);
        }
        let (w, h) = self.view();
        self.engine.zoom_to_fit(w, h);
        self.saved = self.engine.doc_generation();
        self.backed_up = self.saved;
        Ok(())
    }

    pub fn open(&mut self, path: &Path) -> Result<(), String> {
        if !is_document(path) {
            return self.start_with(|s| s.import_file(path, None, f64::INFINITY));
        }
        let seen = disk::stamp(path);
        self.load(file::read(path)?)?;
        let base = self.engine.to_json();
        disk::settle_on(self, path.to_path_buf(), seen, base);
        self.remember();
        self.forget_backups();
        Ok(())
    }

    /// Starts a new document with what is imported from a picture or another
    /// app's file. That file itself is never written to.
    pub fn start_with(&mut self, import: impl FnOnce(&mut State) -> Result<(), String>) -> Result<(), String> {
        let before = std::mem::replace(&mut self.engine, new_engine(&self.cache));
        let imported = import(self);
        let made = std::mem::replace(&mut self.engine, before);
        imported?;
        if let Some(q) = self.pages.back_mut() {
            // The user chooses first.
            q.starts = true;
            return Ok(());
        }
        let assets = self.cache.borrow().images.used(&made.image_keys());
        let notice = self.notice.take();
        self.load(file::Loaded { json: made.to_json(), assets, original: None })?;
        self.path = None;
        self.forget_backups();
        self.notice = notice;
        Ok(())
    }

    /// Adds what is in a file to the document. A picture is at most `largest`
    /// wide and high.
    fn import_file(&mut self, path: &Path, at: Option<(f64, f64)>, largest: f64) -> Result<(), String> {
        let bytes = std::fs::read(path).map_err(|e| format!("“{}” can't be opened: {e}.", file::name(path)))?;
        let is = |kind| path.extension().is_some_and(|e| e.eq_ignore_ascii_case(kind));
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let imported = if is("svg") {
            self.import_svg(&String::from_utf8_lossy(&bytes), &name, at)
        } else if is("pdf") || is("ai") {
            pages::read(bytes).and_then(|file| {
                if file.sizes().len() == 1 {
                    return self.import_pages(&file, vec![0], &name, at);
                }
                self.pages.push_back(Question::new(file, &name, at));
                Ok(())
            })
        } else {
            self.place_image(bytes, at, largest)
        };
        imported.map_err(|e| format!("“{}” can't be imported. {e}", file::name(path)))
    }

    /// Puts back what a crashed session had not saved.
    pub fn recover(&mut self, backup: PathBuf) -> Result<(), String> {
        let doc = file::read(&backup)?;
        let original = doc.original.clone();
        self.load(doc)?;
        self.path.clone_from(&original);
        if let Some(path) = original {
            // The changes here are told apart from what is in the file now.
            let seen = disk::stamp(&path);
            if let Ok(saved) = file::read(&path) {
                disk::settle_on(self, path, seen, saved.json);
            }
        }
        self.recovered = Some(backup);
        self.saved = self.saved.wrapping_sub(1);
        self.backed_up = self.saved;
        self.notice = Some("Ligma closed unexpectedly last time. Your unsaved changes are back.".into());
        Ok(())
    }

    /// The document as a file, with the pictures it uses.
    fn encoded(&self, doc: &str) -> String {
        let assets = self.cache.borrow().images.used(&self.engine.image_keys());
        file::encode(doc, &assets, None)
    }

    /// A picture of the document for the Finder. A file without one is fine,
    /// so whatever goes wrong here never gets in the way of saving.
    fn preview(&self) -> Option<Vec<u8>> {
        let draw = || {
            let DrawCache { type_, images, .. } = &mut *self.cache.borrow_mut();
            overview(self.engine.nodes(), PREVIEW_SIZE, Assets { type_, image: &|key| images.rgba(key) })
        };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(draw)).ok().flatten()
    }

    pub fn save_to(&mut self, path: PathBuf) -> Result<(), String> {
        self.settle();
        let path = disk::before_saving(self, path)?;
        let doc = self.engine.to_json();
        let mut file = self.encoded(&doc);
        if let Some(picture) = self.preview() {
            file = file::with_preview(file, &picture);
        }
        file::write(&path, file.as_bytes())
            .map_err(|e| format!("“{}” can't be saved: {e}. Your changes are still here.", file::name(&path)))?;
        if self.cloud.open.is_some() {
            // The window stays on the cloud file.
            self.notice = Some(format!("A copy is saved as “{}”.", file::name(&path)));
            return Ok(());
        }
        let seen = disk::stamp(&path);
        disk::settle_on(self, path, seen, doc);
        self.saved = self.engine.doc_generation();
        self.remember();
        self.forget_backups();
        Ok(())
    }

    pub fn remember(&self) {
        if let (Some(dir), Some(path)) = (&self.data, &self.path) {
            file::remember(dir, path);
            menus::recent_changed(Some(path));
        }
    }

    pub fn forget_backups(&mut self) {
        self.backed_up = self.engine.doc_generation();
        if let Some(b) = &self.backup {
            b.clear();
        }
        if let Some(p) = self.recovered.take() {
            file::forget(&p);
        }
    }

    /// Hands over a crash backup to write when there is something new to
    /// protect.
    pub fn backup_due(&mut self) -> Option<BackupJob> {
        let now = self.engine.doc_generation();
        // An open cloud file is kept in a place of its own.
        if self.cloud.open.is_some() || !self.dirty() || now == self.backed_up || self.engine.dragging() {
            return None;
        }
        let to = self.backup.as_ref()?.path().to_path_buf();
        self.backed_up = now;
        Some(BackupJob {
            to,
            doc: self.engine.to_json(),
            assets: self.cache.borrow().images.used(&self.engine.image_keys()),
            original: self.path.clone(),
            replaces: self.recovered.take(),
        })
    }

    /// Places a picture centered on a point of the canvas, at most `largest`
    /// wide and high.
    pub fn place_image(&mut self, bytes: Vec<u8>, at: Option<(f64, f64)>, largest: f64) -> Result<(), String> {
        let pic = self.cache.borrow_mut().images.import(bytes)?;
        let (vw, vh) = self.view();
        let (sx, sy) = at.unwrap_or((vw / 2.0, vh / 2.0));
        let (w, h) = (f64::from(pic.width), f64::from(pic.height));
        let k = (largest / w.max(h)).min(1.0);
        let (w, h) = ((w * k).round().max(1.0), (h * k).round().max(1.0));
        let (x, y) = self.to_world(sx, sy);
        self.engine.add_image(&pic.key, x - w / 2.0, y - h / 2.0, w, h);
        Ok(())
    }

    /// Imports SVG artwork as layers, centered on a point of the canvas.
    pub fn import_svg(&mut self, svg: &str, name: &str, at: Option<(f64, f64)>) -> Result<(), String> {
        let (vw, vh) = self.view();
        let (sx, sy) = at.unwrap_or((vw / 2.0, vh / 2.0));
        let (x, y) = self.to_world(sx, sy);
        let cache = &mut *self.cache.borrow_mut();
        let art = self.engine.import_svg(svg, name, x, y, &mut Measure(&mut cache.type_))?;
        for image in art.images {
            cache.images.insert(image.hash, image.bytes.into());
        }
        if !art.skipped.is_empty() {
            let list = listed(&art.skipped);
            self.notice = Some(format!("“{name}” is imported. Ligma left out or simplified: {list}."));
        }
        Ok(())
    }

    /// Imports pages of a PDF or Illustrator file, counted from 0, as frames.
    pub fn import_pages(
        &mut self,
        file: &Arc<PdfFile>,
        pages: Vec<usize>,
        name: &str,
        at: Option<(f64, f64)>,
    ) -> Result<(), String> {
        let pdf = pages::import(file, pages, self.families.clone())?;
        let (vw, vh) = self.view();
        let (sx, sy) = at.unwrap_or((vw / 2.0, vh / 2.0));
        let to = self.to_world(sx, sy);
        self.engine.import_pages(pdf.pages, name, to, (vw, vh))?;
        for image in pdf.images {
            self.cache.borrow_mut().images.insert(image.hash, image.bytes.into());
        }
        let mut problems = Vec::new();
        if !pdf.skipped.is_empty() {
            problems.push(format!("Ligma left out or simplified: {}.", listed(&pdf.skipped)));
        }
        if !pdf.missing_fonts.is_empty() {
            problems.push(format!("Fonts it uses that aren't installed: {}.", pdf.missing_fonts.join(", ")));
        }
        if !problems.is_empty() {
            self.notice = Some(format!("“{name}” is imported. {}", problems.join(" ")));
        }
        Ok(())
    }

    pub fn to_world(&self, sx: f64, sy: f64) -> (f64, f64) {
        let ((px, py), z) = (self.engine.pan(), self.engine.zoom());
        ((sx - px) / z, (sy - py) / z)
    }

    /// One layer in a file format, ready to write.
    pub fn exported(&mut self, id: u32, scale: f64, format: ExportFormat) -> Result<Vec<u8>, String> {
        match format {
            ExportFormat::Pdf => self.pdf(&[id]),
            ExportFormat::Png | ExportFormat::Jpg => {
                let DrawCache { type_, images, .. } = &mut *self.cache.borrow_mut();
                let write = if format == ExportFormat::Jpg { export_jpg } else { export_png };
                write(self.engine.nodes(), id, scale, Assets { type_, image: &|key| images.rgba(key) })
            }
            ExportFormat::Svg => Ok(self.svg(id).into_bytes()),
        }
    }

    /// Layers as the pages of a PDF. Says what couldn't be kept.
    pub fn pdf(&mut self, pages: &[u32]) -> Result<Vec<u8>, String> {
        let title = self.title();
        let DrawCache { type_, images, .. } = &mut *self.cache.borrow_mut();
        let images = &*images;
        let load = move |key: &str| images.bytes(key).cloned();
        let pdf = export_pdf(self.engine.nodes(), pages, &title, Resources { type_, image: &load })?;
        if !pdf.skipped.is_empty() {
            self.notice = Some(format!("The PDF is saved. It couldn't keep: {}.", listed(&pdf.skipped)));
        }
        Ok(pdf.bytes)
    }

    pub fn svg(&self, id: u32) -> String {
        let mut cache = self.cache.borrow_mut();
        self.engine.export_svg(id, &mut crate::painter::Measure(&mut cache.type_))
    }

    /// Opens the rows above a layer that became selected on the canvas.
    pub fn reveal_selection(&mut self) {
        let selection = self.engine.selection();
        let mut up = Vec::new();
        for &id in selection {
            let mut at = id;
            while let Some(p) = self.engine.parent(at) {
                up.push(p.id);
                at = p.id;
            }
        }
        let mut key = selection.to_vec();
        key.extend(&up);
        if key != self.revealed {
            self.revealed = key;
            self.expanded.extend(up);
        }
    }
}

pub struct BackupJob {
    pub to: PathBuf,
    doc: String,
    assets: file::Assets,
    original: Option<PathBuf>,
    replaces: Option<PathBuf>,
}

impl BackupJob {
    /// Slow with large pictures, so it runs off the UI thread.
    pub fn write(self) {
        let text = file::encode(&self.doc, &self.assets, self.original.as_deref());
        if file::write(&self.to, text.as_bytes()).is_ok()
            && let Some(old) = self.replaces
        {
            file::forget(&old);
        }
    }
}

macro_rules! commands {
    ($($cmd:ident $menu:literal $title:tt $keys:literal $needs:ident,)*) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum Cmd { $($cmd),* }

        /// Every command, in menu order.
        pub const COMMANDS: &[Command] = &[$(Command {
            cmd: Cmd::$cmd, menu: $menu, title: $title, keys: $keys, needs: Needs::$needs,
        }),*];
    };
}

pub struct Command {
    pub cmd: Cmd,
    pub menu: &'static str,
    pub title: &'static str,
    /// `mod` is ⌘ on a Mac and Ctrl elsewhere.
    pub keys: &'static str,
    pub needs: Needs,
}

/// When a command applies. `File` commands also work while typing in a field.
#[derive(Clone, Copy, PartialEq)]
pub enum Needs {
    File,
    Nothing,
    Undo,
    Redo,
    One,
    Some,
    Two,
    Three,
    /// Layers to align, or one inside a frame.
    Align,
    /// A layer to give the copied style.
    Style,
    /// At least one frame at the top of the document.
    Frames,
    /// At least one layer.
    Layers,
    /// A document with a file on this computer.
    OnDisk,
    /// A document that isn't in the cloud.
    Local,
    Cloud,
    /// A cloud file that may be changed.
    Editor,
}

const SHOW_FILE: &str = if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in Folder" };

commands! {
    New "File" "New" "mod+n" File,
    Open "File" "Open…" "mod+o" File,
    OpenCloud "File" "Open from Cloud…" "mod+shift+o" File,
    Close "File" "Close Window" "mod+w" File,
    Save "File" "Save" "mod+s" File,
    SaveAs "File" "Save As…" "mod+shift+s" File,
    SaveCloud "File" "Save to Cloud…" "" Local,
    RenameCloud "File" "Rename Cloud File…" "" Editor,
    ShareCloud "File" "Share in Browser…" "" Cloud,
    PlaceImage "File" "Place Image, SVG or PDF…" "mod+shift+k" File,
    Export "File" "Export Selection…" "mod+shift+e" Some,
    ExportAll "File" "Export All Frames…" "" Frames,
    ExportPages "File" "Export Frames to PDF…" "mod+alt+e" Frames,
    Reveal "File" SHOW_FILE "" OnDisk,
    Print "File" "Print…" "mod+p" Layers,
    Undo "Edit" "Undo" "mod+z" Undo,
    Redo "Edit" "Redo" "mod+shift+z" Redo,
    Cut "Edit" "Cut" "mod+x" Some,
    Copy "Edit" "Copy" "mod+c" Some,
    CopyPng "Edit" "Copy as PNG" "mod+shift+c" One,
    CopySvg "Edit" "Copy as SVG" "" One,
    Paste "Edit" "Paste" "mod+v" Nothing,
    PasteHere "Edit" "Paste in Place" "mod+shift+v" Nothing,
    CopyStyle "Edit" "Copy Style" "mod+alt+c" Some,
    PasteStyle "Edit" "Paste Style" "mod+alt+v" Style,
    Duplicate "Edit" "Duplicate" "mod+d" Some,
    Delete "Edit" "Delete" "" Some,
    SelectAll "Edit" "Select All" "mod+a" Nothing,
    Rename "Edit" "Rename" "mod+r" One,
    ZoomIn "View" "Zoom In" "mod+=" File,
    ZoomOut "View" "Zoom Out" "mod+-" File,
    ZoomActual "View" "Zoom to 100%" "mod+0" File,
    ZoomFit "View" "Zoom to Fit" "mod+1" File,
    ZoomSelection "View" "Zoom to Selection" "mod+2" File,
    Forward "Object" "Bring Forward" "mod+]" Some,
    Front "Object" "Bring to Front" "mod+alt+]" Some,
    Backward "Object" "Send Backward" "mod+[" Some,
    Back "Object" "Send to Back" "mod+alt+[" Some,
    FlipH "Object" "Flip Horizontal" "" Some,
    FlipV "Object" "Flip Vertical" "" Some,
    Group "Object" "Group Selection" "mod+g" Two,
    Ungroup "Object" "Ungroup" "mod+shift+g" Some,
    Frame "Object" "Frame Selection" "mod+alt+g" Some,
    Flatten "Object" "Flatten" "mod+e" Some,
    Union "Object" "Union" "" Two,
    Subtract "Object" "Subtract" "" Two,
    Intersect "Object" "Intersect" "" Two,
    Outline "Object" "Outline Stroke" "" Some,
    Component "Object" "Create Component" "mod+alt+k" Some,
    Instance "Object" "Create Instance" "" One,
    Hide "Object" "Show or Hide" "mod+shift+h" Some,
    Lock "Object" "Lock or Unlock" "mod+shift+l" Some,
    AlignLeft "Arrange" "Align Left" "alt+a" Align,
    AlignCenter "Arrange" "Align Horizontal Centers" "alt+h" Align,
    AlignRight "Arrange" "Align Right" "alt+d" Align,
    AlignTop "Arrange" "Align Top" "alt+w" Align,
    AlignMiddle "Arrange" "Align Vertical Centers" "alt+v" Align,
    AlignBottom "Arrange" "Align Bottom" "alt+s" Align,
    SpreadH "Arrange" "Distribute Horizontally" "" Three,
    SpreadV "Arrange" "Distribute Vertically" "" Three,
    Website "Help" "Ligma on the Web" "" File,
    Releases "Help" "What’s New" "" File,
    Report "Help" "Report a Problem…" "" File,
}

/// Commands that a separator goes before in the menus.
pub const GROUP_STARTS: &[Cmd] = &[
    Cmd::Close, Cmd::SaveCloud, Cmd::PlaceImage, Cmd::Cut, Cmd::CopyStyle, Cmd::Duplicate, Cmd::SelectAll, Cmd::FlipH,
    Cmd::Group, Cmd::Union, Cmd::Component, Cmd::Reveal, Cmd::Hide, Cmd::ZoomActual, Cmd::AlignTop, Cmd::SpreadH,
];

pub fn command(cmd: Cmd) -> &'static Command {
    COMMANDS.iter().find(|c| c.cmd == cmd).expect("every command is in the table")
}

/// What still works on a file that may only be looked at.
const VIEWING: &[Cmd] = &[
    Cmd::New, Cmd::Open, Cmd::OpenCloud, Cmd::SaveAs, Cmd::ShareCloud, Cmd::ZoomIn, Cmd::ZoomOut, Cmd::ZoomActual,
    Cmd::ZoomFit, Cmd::ZoomSelection,
];

pub fn available(s: &State, cmd: Cmd) -> bool {
    if s.cloud.read_only() && !VIEWING.contains(&cmd) {
        return false;
    }
    let n = s.engine.selection().len();
    match command(cmd).needs {
        Needs::File | Needs::Nothing => true,
        Needs::Undo => s.engine.can_undo() || s.typing.is_some(),
        Needs::Redo => s.engine.can_redo(),
        Needs::One => {
            n == 1 && (cmd != Cmd::Instance || s.engine.selected().is_some_and(|n| n.kind == NodeKind::Component))
        }
        Needs::Some => n >= 1,
        Needs::Two => n >= 2,
        Needs::Three => n >= 3,
        Needs::Align => s.engine.can_align(),
        Needs::Style => s.engine.can_paste_style(),
        Needs::Layers => !s.engine.nodes().is_empty(),
        Needs::OnDisk => s.path.is_some(),
        Needs::Frames => !artboards(s.engine.nodes()).is_empty(),
        Needs::Local => s.cloud.open.is_none(),
        Needs::Cloud | Needs::Editor => s.cloud.open.is_some(),
    }
}

/// A command as an entry of a pop-up menu, answering with its title.
pub fn menu_item(s: &State, cmd: Cmd) -> PopupItem {
    let c = command(cmd);
    let item = PopupItem::new(c.title, c.title).enabled(available(s, cmd));
    match c.keys.parse() {
        Ok(keys) => item.key_equivalent(keys),
        Err(_) => item,
    }
}

pub fn run(s: &mut State, cmd: Cmd, tx: &mut Tx) {
    if s.modal() {
        return;
    }
    s.settle();
    if !available(s, cmd) {
        return;
    }
    s.notice = None;
    let (vw, vh) = s.view();
    let e = &mut s.engine;
    // Changing the document under a held pointer would confuse the drag.
    if e.dragging() && !matches!(cmd, Cmd::ZoomIn | Cmd::ZoomOut) {
        return;
    }
    match cmd {
        Cmd::New => windows::new(s),
        Cmd::Open => {
            let types = [DOCUMENT].into_iter().chain(ARTWORK).map(String::from).collect();
            let filters = vec![("Documents and artwork".into(), types)];
            tx.open_files(FileDialogOptions { filters, ..document_dialog(s) }, |s: &mut State, answer, _| {
                if let Some(paths) = all_chosen(s, answer) {
                    windows::open(s, &paths);
                }
            });
        }
        Cmd::Close => leave(s, Next::Close, tx),
        Cmd::Reveal => {
            if let Some(path) = &s.path
                && tx.reveal_path(path).is_err()
            {
                s.notice = Some(format!("“{}” isn't where it was anymore.", file::name(path)));
            }
        }
        Cmd::Print => print(s),
        Cmd::Website => visit(s, "https://ligma.enigmeta.com", tx),
        Cmd::Releases => visit(s, "https://github.com/fdb/ligma/releases", tx),
        Cmd::Report => visit(s, "https://github.com/fdb/ligma/issues/new", tx),
        Cmd::OpenCloud => cloud::show_files(s),
        Cmd::SaveCloud | Cmd::RenameCloud => cloud::ask_name(s, tx),
        Cmd::ShareCloud => cloud::show_in_browser(s, tx),
        Cmd::Save => save(s, None, tx),
        Cmd::SaveAs => save_as(s, None, tx),
        Cmd::PlaceImage => {
            let types = ARTWORK.map(String::from).to_vec();
            let options =
                FileDialogOptions { filters: vec![("Pictures".into(), types)], ..FileDialogOptions::default() };
            tx.open_files(options, |s: &mut State, answer, _| {
                if let Some(paths) = all_chosen(s, answer) {
                    place_files(s, &paths, None);
                }
            });
        }
        Cmd::Export => {
            let ids = e.selection().to_vec();
            export_layers(s, &ids, tx);
        }
        Cmd::ExportAll => {
            let ids: Vec<u32> = artboards(s.engine.nodes());
            export_layers(s, &ids, tx);
        }
        Cmd::ExportPages => export_pages(s, tx),
        Cmd::Undo => {
            if e.pen_active() {
                e.pen_commit();
            }
            e.undo();
        }
        Cmd::Redo => e.redo(),
        Cmd::Cut => {
            clipboard::copy(s, tx);
            s.engine.delete_selection();
        }
        Cmd::Copy => clipboard::copy(s, tx),
        Cmd::CopyPng => {
            if let Some(&id) = e.selection().first() {
                clipboard::copy_png(s, id, tx);
            }
        }
        Cmd::CopySvg => {
            if let Some(&id) = e.selection().first() {
                let svg = s.svg(id);
                tx.copy(svg);
            }
        }
        Cmd::Paste => clipboard::paste(false, tx),
        Cmd::PasteHere => clipboard::paste(true, tx),
        Cmd::CopyStyle => e.copy_style(),
        Cmd::PasteStyle => e.paste_style(),
        Cmd::Duplicate => e.duplicate_selection(),
        Cmd::Delete => e.delete_selection(),
        Cmd::SelectAll => e.select_all(),
        Cmd::Rename => {
            if let Some(&id) = e.selection().first() {
                s.renaming = Some(id);
                tx.focus(format!("name-{id}"), false);
            }
        }
        Cmd::ZoomIn => e.set_zoom(e.zoom() * 1.25, vw / 2.0, vh / 2.0),
        Cmd::ZoomOut => e.set_zoom(e.zoom() / 1.25, vw / 2.0, vh / 2.0),
        Cmd::ZoomActual => e.set_zoom(1.0, vw / 2.0, vh / 2.0),
        Cmd::ZoomFit => e.zoom_to_fit(vw, vh),
        Cmd::ZoomSelection => e.zoom_to_selection(vw, vh),
        Cmd::FlipH => e.flip_selection(true),
        Cmd::FlipV => e.flip_selection(false),
        Cmd::Forward => e.bring_forward(),
        Cmd::Front => e.bring_to_front(),
        Cmd::Backward => e.send_backward(),
        Cmd::Back => e.send_to_back(),
        Cmd::Group => e.group_selection(),
        Cmd::Ungroup => e.ungroup_selection(),
        Cmd::Frame => e.frame_selection(),
        Cmd::Flatten => e.flatten_selection(),
        Cmd::Union => e.boolean_selection("union"),
        Cmd::Subtract => e.boolean_selection("subtract"),
        Cmd::Intersect => e.boolean_selection("intersect"),
        Cmd::Outline => e.outline_stroke(),
        Cmd::Component => e.create_component(),
        Cmd::Instance => e.create_instance(),
        Cmd::Hide => {
            let ids = e.selection().to_vec();
            let show = ids.first().and_then(|&i| e.node(i)).is_some_and(|n| !n.visible);
            e.together(|e| ids.iter().for_each(|&i| e.set_visible(i, show)));
        }
        Cmd::Lock => {
            let ids = e.selection().to_vec();
            let lock = ids.first().and_then(|&i| e.node(i)).is_some_and(|n| !n.locked);
            e.together(|e| ids.iter().for_each(|&i| e.set_locked(i, lock)));
        }
        Cmd::AlignLeft => e.align_selection("left"),
        Cmd::AlignCenter => e.align_selection("hcenter"),
        Cmd::AlignRight => e.align_selection("right"),
        Cmd::AlignTop => e.align_selection("top"),
        Cmd::AlignMiddle => e.align_selection("vcenter"),
        Cmd::AlignBottom => e.align_selection("bottom"),
        Cmd::SpreadH => e.distribute_selection("h"),
        Cmd::SpreadV => e.distribute_selection("v"),
    }
    s.reveal_selection();
}

/// What an import or export couldn't keep, as a phrase.
fn listed(skipped: &[Skipped]) -> String {
    let what = |s: &Skipped| match s.count {
        1 => s.what.to_string(),
        n => format!("{} ({n})", s.what),
    };
    skipped.iter().map(what).collect::<Vec<_>>().join(", ")
}

/// Shows a failure where the user looks, instead of dropping it.
pub fn report<T>(s: &mut State, r: Result<T, String>) -> Option<T> {
    match r {
        Ok(v) => Some(v),
        Err(e) => {
            s.notice = Some(e);
            None
        }
    }
}

fn chosen(s: &mut State, answer: rune::FileDialogResult) -> Option<PathBuf> {
    report(s, answer.map_err(|e| format!("The file dialog can't be shown: {e}."))).flatten()
}

fn all_chosen(s: &mut State, answer: rune::FileDialogFilesResult) -> Option<Vec<PathBuf>> {
    report(s, answer.map_err(|e| format!("The file dialog can't be shown: {e}."))).flatten()
}

/// Drops or picks files, each a step further than the last. The view's middle
/// is where they go without a point.
pub fn place_files(s: &mut State, paths: &[PathBuf], at: Option<(f64, f64)>) {
    if s.cloud.read_only() {
        s.notice = Some("You can only look at this file.".into());
        return;
    }
    let (vw, vh) = s.view();
    let (x, y) = at.unwrap_or((vw / 2.0, vh / 2.0));
    let mut notices = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        let step = 24.0 * i as f64;
        let placed = s.import_file(path, Some((x + step, y + step)), PLACED_SIZE);
        report(s, placed);
        notices.extend(s.notice.take());
    }
    s.notice = (!notices.is_empty()).then(|| notices.join(" "));
}

fn document_dialog(s: &State) -> FileDialogOptions {
    FileDialogOptions {
        directory: folder(s),
        filters: vec![("Ligma documents".into(), vec![DOCUMENT.into()])],
        ..FileDialogOptions::default()
    }
}

pub fn save(s: &mut State, next: Option<Next>, tx: &mut Tx) {
    if s.cloud.open.is_some() {
        match next {
            Some(next) => leave(s, next, tx),
            None => cloud::save_now(s),
        }
        return;
    }
    match s.path.clone() {
        Some(path) => {
            let conflicts = s.engine.conflict_count();
            let saved = s.save_to(path);
            if report(s, saved).is_none() {
                return;
            }
            if s.engine.conflict_count() > conflicts {
                // The file changed on disk, and there is something to choose.
                windows::stay(s);
            } else if let Some(next) = next {
                go(s, next, tx);
            }
        }
        None => save_as(s, next, tx),
    }
}

fn save_as(s: &mut State, next: Option<Next>, tx: &mut Tx) {
    let options = FileDialogOptions { file_name: Some(format!("{}.ligma", s.title())), ..document_dialog(s) };
    tx.save_file(options, move |s: &mut State, answer, tx| {
        let Some(mut path) = chosen(s, answer) else { return windows::stay(s) };
        if path.extension().is_none() {
            path.set_extension("ligma");
        }
        let saved = s.save_to(path);
        if report(s, saved).is_some()
            && let Some(next) = next
        {
            go(s, next, tx);
        }
    });
}

/// Whether there is nothing to lose by moving on. Otherwise this asks about
/// unsaved changes, or sends the last ones to the cloud, and moves on later.
pub fn ready(s: &mut State, next: &Next) -> bool {
    s.settle();
    if s.cloud.open.is_some() {
        return cloud::ready(s, next);
    }
    if !s.dirty() {
        return true;
    }
    s.prompt = Some(Prompt(next.clone()));
    if let Some(w) = s.window.as_ref().filter(|_| menus::asks(s)) {
        menus::ask(&w.handle);
    }
    false
}

/// Moves on from this document once it is safe.
pub fn leave(s: &mut State, next: Next, tx: &mut Tx) {
    if ready(s, &next) {
        go(s, next, tx);
    }
}

/// Moves on without asking.
pub fn go(s: &mut State, next: Next, tx: &mut Tx) {
    s.prompt = None;
    match next {
        Next::Close => windows::close(s, tx),
        Next::Quit => windows::quit(s, tx),
    }
}

/// What to do with unsaved changes.
pub enum Answer {
    Save,
    Discard,
    Cancel,
}

pub fn answer(s: &mut State, answer: Answer, tx: &mut Tx) {
    let Some(Prompt(next)) = s.prompt.take() else { return };
    match answer {
        Answer::Save => save(s, Some(next), tx),
        Answer::Discard => go(s, next, tx),
        Answer::Cancel => windows::stay(s),
    }
}

/// Goes back to work instead of moving on.
pub fn call_off(s: &mut State) {
    s.prompt = None;
    windows::stay(s);
}

fn visit(s: &mut State, url: &str, tx: &mut Tx) {
    if tx.open_url(url).is_err() {
        s.notice = Some("Your browser can't be opened.".into());
    }
}

/// Prints the selected frames, all frames, or else every layer, each on a
/// page of its own.
fn print(s: &mut State) {
    let pages = pages(s);
    let pages = if pages.is_empty() { s.engine.nodes().iter().map(|n| n.id).collect() } else { pages };
    let wide = pages.first().and_then(|&id| s.engine.node(id)).is_some_and(|n| n.w > n.h);
    let orientation = if wide { PageOrientation::Landscape } else { PageOrientation::Portrait };
    let name = s.title();
    let pdf = s.pdf(&pages);
    s.notice = None;
    let Some(pdf) = report(s, pdf) else { return };
    let options = PrintOptions::new().job_name(name).orientation(orientation).paper_size(PaperSize::A4);
    match print_pdf(pdf, options) {
        Ok(PrintOutcome::Submitted | PrintOutcome::Cancelled) => {}
        Ok(PrintOutcome::Unsupported) => s.notice = Some("There is no way to print here. Export a PDF instead.".into()),
        Err(e) => s.notice = Some(format!("This can't be printed: {e}.")),
    }
}

/// One file to export.
struct Export {
    id: u32,
    scale: f64,
    format: ExportFormat,
}

/// Exports layers at every size saved with them, or as a PNG when they have
/// none. One file gets a name in a dialog; several go to a folder.
fn export_layers(s: &mut State, ids: &[u32], tx: &mut Tx) {
    let nodes = ids.iter().filter_map(|&id| s.engine.node(id));
    let files: Vec<Export> = nodes
        .flat_map(|n| {
            let plain = Export { id: n.id, scale: 1.0, format: ExportFormat::Png };
            let saved = n.export_presets.iter().map(|p| Export { id: n.id, scale: p.scale, format: p.format });
            let none = n.export_presets.is_empty().then_some(plain);
            saved.chain(none).collect::<Vec<_>>()
        })
        .collect();
    if let [ref one] = files[..] {
        return export(s, one.id, one.scale, one.format, tx);
    }
    let options = FileDialogOptions { directory: folder(s), ..FileDialogOptions::default() };
    tx.open_folder(options, move |s: &mut State, answer, _| {
        let Some(dir) = chosen(s, answer) else { return };
        let written = write_all(s, &files, &dir);
        if let Some(count) = report(s, written) {
            s.notice = Some(format!("{count} files are exported to “{}”.", file::name(&dir)));
        }
    });
}

/// Writes files under the names of their layers. A name that is taken, on
/// disk or by another layer, gets a number.
fn write_all(s: &mut State, files: &[Export], dir: &Path) -> Result<usize, String> {
    let mut used = HashSet::new();
    for f in files {
        let (stem, ext) = export_name(s, f);
        let mut path = dir.join(format!("{stem}.{ext}"));
        for n in 2.. {
            if used.insert(path.clone()) && !path.exists() {
                break;
            }
            path = dir.join(format!("{stem} {n}.{ext}"));
        }
        let bytes = s.exported(f.id, f.scale, f.format)?;
        file::write(&path, &bytes).map_err(|e| format!("“{}” can't be saved: {e}.", file::name(&path)))?;
    }
    Ok(files.len())
}

fn folder(s: &State) -> Option<PathBuf> {
    s.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf)
}

/// A name without what file systems refuse.
fn safe(name: &str) -> String {
    let bad = |c: char| "/\\:*?\"<>|".contains(c) || c.is_control();
    name.chars().map(|c| if bad(c) { '-' } else { c }).collect()
}

/// A file name for a layer, and its extension.
fn export_name(s: &State, f: &Export) -> (String, &'static str) {
    let mut stem = safe(s.engine.node(f.id).map_or("Layer", |n| n.name.trim()));
    if stem.is_empty() {
        stem = "Layer".into();
    }
    if matches!(f.format, ExportFormat::Png | ExportFormat::Jpg) && f.scale != 1.0 {
        stem += &format!("@{}x", f.scale);
    }
    (stem, f.format.name())
}

pub fn export(s: &mut State, id: u32, scale: f64, format: ExportFormat, tx: &mut Tx) {
    let (stem, ext) = export_name(s, &Export { id, scale, format });
    let kind = match format {
        ExportFormat::Png => "PNG picture",
        ExportFormat::Jpg => "JPEG picture",
        ExportFormat::Svg => "SVG drawing",
        ExportFormat::Pdf => "PDF document",
    };
    export_to(s, &stem, ext, kind, tx, move |s| s.exported(id, scale, format));
}

/// Writes the selected artboards, or else every one, as the pages of one PDF.
/// The selected frames, or else all of them.
fn pages(s: &State) -> Vec<u32> {
    let all = artboards(s.engine.nodes());
    let chosen: Vec<u32> = all.iter().copied().filter(|id| s.engine.selection().contains(id)).collect();
    if chosen.is_empty() { all } else { chosen }
}

fn export_pages(s: &mut State, tx: &mut Tx) {
    let pages = pages(s);
    export_to(s, &s.title(), "pdf", "PDF document", tx, move |s| s.pdf(&pages));
}

/// Asks where to put a file, and writes it there.
fn export_to(
    s: &State,
    name: &str,
    ext: &str,
    kind: &str,
    tx: &mut Tx,
    contents: impl FnOnce(&mut State) -> Result<Vec<u8>, String> + 'static,
) {
    let options = FileDialogOptions {
        file_name: Some(format!("{}.{ext}", safe(name))),
        directory: folder(s),
        filters: vec![(kind.into(), vec![ext.into()])],
        ..FileDialogOptions::default()
    };
    tx.save_file(options, move |s: &mut State, answer, _| {
        let Some(path) = chosen(s, answer) else { return };
        let done = contents(s).and_then(|bytes| {
            file::write(&path, &bytes).map_err(|e| format!("“{}” can't be saved: {e}.", file::name(&path)))
        });
        report(s, done);
    });
}
