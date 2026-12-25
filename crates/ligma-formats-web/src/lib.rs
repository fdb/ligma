//! WebAssembly bindings for the file formats in `ligma-formats`. A module of
//! its own, so that opening the editor doesn't download them.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use ligma_formats::pdf_export::{export_pdf, Resources};
use ligma_render::svg_import::Skipped;
use ligma_render::typeset::{covers, FontData, FontSource, Typesetter, DEFAULT_FAMILY};
use serde::Serialize;
use wasm_bindgen::prelude::*;

/// Writes a PDF in rounds: the browser can't hand over its own fonts, so
/// each [`run`](PdfExport::run) reports the files it had to do without, and
/// the caller fetches them and runs again.
#[wasm_bindgen]
pub struct PdfExport {
    doc: ligma_editor::Engine,
    pages: Vec<u32>,
    title: String,
    fonts: Rc<RefCell<Fonts>>,
    images: HashMap<String, Arc<[u8]>>,
}

#[derive(Default)]
struct Fonts {
    /// By lower-case family, weight and italic.
    files: HashMap<(String, u16, bool), FontData>,
    fallbacks: Vec<FontData>,
    needs: Needs,
}

#[derive(Default, Serialize)]
struct Needs {
    fonts: BTreeSet<(String, u16, bool)>,
    images: BTreeSet<String>,
    /// Characters that no font so far can draw.
    characters: BTreeSet<char>,
}

#[derive(Serialize)]
struct Report<'a> {
    needs: &'a Needs,
    skipped: Vec<Skipped>,
}

struct Shared(Rc<RefCell<Fonts>>);

impl FontSource for Shared {
    fn load(&mut self, family: &str, weight: u16, italic: bool) -> Option<FontData> {
        if family.eq_ignore_ascii_case(DEFAULT_FAMILY) {
            return None; // bundled
        }
        let fonts = &mut *self.0.borrow_mut();
        let found = fonts.files.get(&(family.to_lowercase(), weight, italic)).cloned();
        if found.is_none() {
            fonts.needs.fonts.insert((family.to_string(), weight, italic));
        }
        found
    }

    fn fallback(&mut self, c: char, _weight: u16, _italic: bool) -> Option<FontData> {
        let fonts = &mut *self.0.borrow_mut();
        let found = fonts.fallbacks.iter().find(|f| covers(f, c)).cloned();
        if found.is_none() {
            fonts.needs.characters.insert(c);
        }
        found
    }
}

fn font(bytes: Vec<u8>, italic: bool) -> FontData {
    FontData { bytes: Arc::new(bytes), index: 0, italic }
}

#[wasm_bindgen]
impl PdfExport {
    /// `doc` is a document as JSON, and `pages` the layers to give a page each.
    #[wasm_bindgen(constructor)]
    pub fn new(doc: &str, pages: Vec<u32>, title: &str) -> Result<PdfExport, JsError> {
        console_error_panic_hook::set_once();
        let mut engine = ligma_editor::Engine::new();
        if !engine.load_json(doc) {
            return Err(JsError::new("The document can't be read."));
        }
        Ok(PdfExport { doc: engine, pages, title: title.to_string(), fonts: Rc::default(), images: HashMap::new() })
    }

    /// Adds a family's TrueType or OpenType file for one style.
    pub fn add_font(&mut self, family: &str, weight: u16, italic: bool, is_italic: bool, bytes: Vec<u8>) {
        let key = (family.to_lowercase(), weight, italic);
        self.fonts.borrow_mut().files.insert(key, font(bytes, is_italic));
    }

    /// Adds a font for characters that the chosen families lack.
    pub fn add_fallback(&mut self, bytes: Vec<u8>) {
        self.fonts.borrow_mut().fallbacks.push(font(bytes, false));
    }

    pub fn add_image(&mut self, hash: &str, bytes: Vec<u8>) {
        self.images.insert(hash.to_string(), bytes.into());
    }

    /// Writes the PDF with what has been added so far.
    pub fn run(&mut self) -> Result<PdfResult, JsError> {
        self.fonts.borrow_mut().needs = Needs::default();
        let mut type_ = Typesetter::new(Box::new(Shared(self.fonts.clone())));
        let (images, fonts) = (&self.images, &self.fonts);
        let image = |hash: &str| {
            let found = images.get(hash).cloned();
            if found.is_none() {
                fonts.borrow_mut().needs.images.insert(hash.to_string());
            }
            found
        };
        let res = Resources { type_: &mut type_, image: &image };
        let pdf = export_pdf(self.doc.nodes(), &self.pages, &self.title, res).map_err(|e| JsError::new(&e))?;
        let needs = &self.fonts.borrow().needs;
        let report = serde_json::to_string(&Report { needs, skipped: pdf.skipped })?;
        Ok(PdfResult { bytes: pdf.bytes, report })
    }
}

#[wasm_bindgen]
pub struct PdfResult {
    bytes: Vec<u8>,
    report: String,
}

#[wasm_bindgen]
impl PdfResult {
    pub fn bytes(&self) -> Vec<u8> {
        self.bytes.clone()
    }

    /// `{ needs: { fonts: [[family, weight, italic]], images: [hash],
    /// characters: [char] }, skipped: [{ what, count }] }` as JSON.
    pub fn report(&self) -> String {
        self.report.clone()
    }
}
