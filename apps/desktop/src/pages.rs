//! Choosing the pages of a PDF: a question with a preview of each page.

use std::collections::{HashSet, VecDeque};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, OnceLock};

use ligma_editor::{MAX_PAGES, pages_text, parse_pages};
use ligma_formats::pdf_import::{PdfFile, PdfImport};
use rune::tok::TextStyle;
use rune::{AppHandle, Color, El, Key, Pixels, ScrollSpec, TextEdit, Tx, col, el, row, text, text_input};

use crate::app::{State, report};
use crate::ui::{self, BODY, SMALL};
use crate::windows;

/// The side of the square that a preview fits in, in points.
const SIDE: f32 = 128.0;
const TILE: (f32, f32) = (146.0, 164.0);
const GAP: f32 = 4.0;
const ACROSS: usize = 4;

/// Reading deeply nested files needs room.
const STACK: usize = 64 << 20;

/// Runs the PDF reader on a thread of its own. Nothing in a file from
/// elsewhere may end the app: a crash of the reader only ends that thread.
fn apart<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(work)
        .map_err(|e| format!("The PDF reader can't start: {e}."))?
        .join()
        .unwrap_or_else(|_| Err("This PDF is damaged.".to_string()))
}

pub fn read(bytes: Vec<u8>) -> Result<Arc<PdfFile>, String> {
    apart(move || PdfFile::open(bytes).map(Arc::new))
}

/// Turns pages, counted from 0, into layers.
pub fn import(file: &Arc<PdfFile>, pages: Vec<usize>, families: Vec<String>) -> Result<PdfImport, String> {
    let file = file.clone();
    apart(move || file.import(&pages, &families))
}

/// The question which pages of a file to open.
pub struct Question {
    name: String,
    file: Arc<PdfFile>,
    sizes: Rc<[(f32, f32)]>,
    pub edit: TextEdit,
    /// The page that a range is selected from.
    from: usize,
    /// Where the pages go in this document, in points from its corner.
    at: Option<(f64, f64)>,
    /// Whether the pages become a document, instead of going into this one.
    pub starts: bool,
    /// Whether the window is only here for this question.
    pub alone: bool,
    previews: Previews,
}

impl Question {
    pub fn new(file: Arc<PdfFile>, name: &str, at: Option<(f64, f64)>) -> Question {
        let sizes: Rc<[_]> = file.sizes().into();
        let mut edit = TextEdit::new(all(sizes.len()));
        edit.set_selection(0, edit.text.len());
        let previews = Previews { drawn: sizes.iter().map(|_| OnceLock::new()).collect(), asks: OnceLock::new() };
        Question { name: name.to_string(), file, sizes, edit, from: 0, at, starts: false, alone: false, previews }
    }

    fn chosen(&self) -> Result<Vec<usize>, String> {
        parse_pages(&self.edit.text, self.sizes.len())
    }

    fn choose(&mut self, pages: &[usize]) {
        self.edit = TextEdit::new(pages_text(pages));
    }

    /// Chooses a page like the rows of a list.
    fn press(&mut self, page: usize, range: bool, more: bool) {
        if range {
            let (a, b) = (self.from.min(page), self.from.max(page));
            return self.choose(&(a..=b).collect::<Vec<_>>());
        }
        self.from = page;
        let mut pages = vec![page];
        if more {
            pages = self.chosen().unwrap_or_default();
            match pages.binary_search(&page) {
                Ok(i) => drop(pages.remove(i)),
                Err(i) => pages.insert(i, page),
            }
        }
        self.choose(&pages);
    }

    /// Draws all previews before going on, for a picture of the window.
    pub fn draw_now(&self) {
        for (page, slot) in self.previews.drawn.iter().enumerate() {
            let _ = slot.set(draw(&self.file, page));
        }
    }

    #[cfg(test)]
    pub fn preview(&self, page: usize) -> Option<Pixels> {
        self.previews.drawn[page].get().cloned().flatten()
    }
}

fn all(count: usize) -> String {
    pages_text(&(0..count.min(MAX_PAGES)).collect::<Vec<_>>())
}

// ----- previews -----

type Drawn = Arc<[OnceLock<Option<Pixels>>]>;

/// Previews are drawn on a thread that goes away with the question.
struct Previews {
    /// None in a slot is a page that can't be drawn.
    drawn: Drawn,
    asks: OnceLock<Sender<usize>>,
}

impl Previews {
    /// Asks for a page that is about to show.
    fn ask(&self, file: &Arc<PdfFile>, page: usize, window: &AppHandle<State>) {
        let asks = self.asks.get_or_init(|| {
            let (send, asks) = mpsc::channel();
            let (file, drawn, window) = (file.clone(), self.drawn.clone(), window.clone());
            // Without a thread the pages stay blank, and can still be opened.
            let _ = std::thread::Builder::new()
                .stack_size(STACK)
                .spawn(move || draw_asked(&file, &drawn, &asks, &window));
            send
        });
        let _ = asks.send(page);
    }
}

fn draw_asked(file: &PdfFile, drawn: &Drawn, asks: &Receiver<usize>, window: &AppHandle<State>) {
    let mut waiting = VecDeque::new();
    loop {
        if waiting.is_empty() {
            let Ok(page) = asks.recv() else { return };
            waiting.push_back(page);
        }
        // What was asked for last is what the user looks at now.
        let mut new = Vec::new();
        loop {
            match asks.try_recv() {
                Ok(page) => new.push(page),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        for page in new.into_iter().rev() {
            waiting.push_front(page);
        }
        let Some(page) = waiting.pop_front() else { continue };
        if drawn[page].get().is_none() {
            let _ = drawn[page].set(draw(file, page));
            window.update(|_, _| {});
        }
    }
}

fn draw(file: &PdfFile, page: usize) -> Option<Pixels> {
    let side = (SIDE * 2.0) as u16;
    let draw = std::panic::AssertUnwindSafe(|| file.thumbnail(page, side));
    let small = std::panic::catch_unwind(draw).ok().flatten()?;
    Some(Pixels::from_rgba(small.width, small.height, small.rgba))
}

// ----- answers -----

/// Opens the chosen pages, unless what was typed makes no sense yet.
fn open(s: &mut State) {
    let Some(pages) = s.pages.front().and_then(|q| q.chosen().ok()) else { return };
    let Some(q) = s.pages.pop_front() else { return };
    let Question { name, file, at, starts, .. } = q;
    let import = |s: &mut State| {
        s.import_pages(&file, pages, &name, at).map_err(|e| format!("“{name}” can't be imported. {e}"))
    };
    let opened = if starts { s.start_with(import) } else { import(s) };
    report(s, opened);
}

fn cancel(s: &mut State) {
    if s.pages.pop_front().is_some_and(|q| q.alone)
        && let Some(w) = &s.window
    {
        w.handle.update(windows::close);
    }
}

// ----- the dialog -----

pub fn dialog(s: &State, window: (f32, f32)) -> Option<El> {
    let q = s.pages.front()?;
    let chosen = q.chosen();
    let (title, count) = (format!("Choose pages of “{}”", q.name), q.sizes.len());
    let input = text_input(&q.edit, BODY)
        .key("pages-typed")
        .label("Pages")
        .placeholder("1-10, 12", ui::zinc_400())
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .color(ui::zinc_800())
        .autofocus()
        .on_edit_opt(|s: &mut State| s.pages.front_mut().map(|q| &mut q.edit))
        .on_input_key(|s: &mut State, ev, _: &mut Tx| {
            let enter = ev.key == Key::Enter;
            if enter {
                open(s);
            }
            enter
        });
    let every = if count > MAX_PAGES { format!("First {MAX_PAGES} Pages") } else { "All Pages".to_string() };
    let typed = row()
        .key("pages-row")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(text("Pages").font(BODY).color(ui::zinc_700()))
        .child(ui::well("pages-well").w(180.0).child(input))
        .child(text(format!("of {count}")).font(BODY).color(ui::zinc_500()).grow(1.0))
        .child(ui::button("pages-all", &every, false, |s, _| {
            if let Some(q) = s.pages.front_mut() {
                q.edit = TextEdit::new(all(q.sizes.len()));
            }
        }));
    let (hint, color) = match &chosen {
        Ok(_) => ("Every page becomes a frame. Click for one page, Shift-click for a range.", ui::zinc_500()),
        Err(problem) => (problem.as_str(), ui::red_600()),
    };
    let ready = chosen.as_ref().map_or(0, Vec::len);
    let verb = if ready == 1 { "Open 1 Page".to_string() } else { format!("Open {ready} Pages") };
    let answers = row()
        .key("pages-answers")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(text(hint.to_string()).font(BODY).color(color).wrap().grow(1.0).min_w(0.0))
        .child(ui::button("pages-cancel", "Cancel", false, |s, _| cancel(s)))
        .child(ui::button("pages-open", &verb, true, |s, _| open(s)).disabled(ready == 0));
    let chosen: Rc<HashSet<usize>> = Rc::new(chosen.unwrap_or_default().into_iter().collect());
    let grid = col().key("pages-grid").w_full().gap(GAP).virtual_grid(
        count,
        TILE,
        |_: &State, page| format!("page-{page}").into(),
        move |s: &State, page| s.pages.front().map_or_else(el, |q| tile(s, q, page, chosen.contains(&page))),
    );
    let list = col()
        .key("pages-list")
        .w_full()
        .h((window.1 - 250.0).clamp(TILE.1, 3.0 * (TILE.1 + GAP)))
        .scroll(ScrollSpec::default())
        .child(grid.virtual_grid_cols(ACROSS));
    let card = col()
        .key("pages-card")
        .w(ACROSS as f32 * (TILE.0 + GAP) + 40.0)
        .padding(20.0)
        .gap(12.0)
        .radius(12.0)
        .fill(ui::white())
        .shadow(12.0, 40.0, Color::BLACK.alpha(0.25))
        .hit()
        .child(text(title).font(TextStyle::new(14.0, 600.0)).color(ui::zinc_800()).truncate())
        .child(typed)
        .child(list)
        .child(answers);
    Some(
        el().key("pages-scrim")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .center()
            .fill(Color::BLACK.alpha(0.25))
            .modal(false, cancel)
            .hit()
            .child(card),
    )
}

fn tile(s: &State, q: &Question, page: usize, chosen: bool) -> El {
    let (w, h) = q.sizes[page];
    let k = SIDE / w.max(h).max(1.0);
    let sheet = el()
        .size((w * k).max(1.0), (h * k).max(1.0))
        .fill(ui::white())
        .border(1.0, ui::zinc_300());
    let sheet = match q.previews.drawn[page].get() {
        Some(Some(picture)) => sheet.pixels(picture),
        Some(None) => sheet,
        None => {
            if let Some(w) = &s.window {
                q.previews.ask(&q.file, page, &w.handle);
            }
            sheet
        }
    };
    let number = format!("{}", page + 1);
    let tile = col()
        .key(format!("page-{page}"))
        .size(TILE.0, TILE.1)
        .center()
        .gap(6.0)
        .radius(8.0)
        .label(format!("Page {number}"))
        .checked(chosen)
        .keyboard_focus_only()
        .on_press(move |s: &mut State, tx: &mut Tx| {
            let mods = tx.mods();
            if let Some(q) = s.pages.front_mut() {
                q.press(page, mods.shift, mods.cmd);
            }
        })
        .on_double_press(|s: &mut State, _: &mut Tx| open(s))
        .child(el().size(SIDE, SIDE).center().child(sheet))
        .child(text(number).font(SMALL).color(if chosen { ui::sky_600() } else { ui::zinc_500() }));
    if chosen { tile.fill(ui::sky_50()) } else { tile.hover_fill(ui::zinc_100()) }
}
