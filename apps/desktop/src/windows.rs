//! The windows: every document has one of its own, with its own state. On a
//! Mac the first window stays behind, hidden, when the last one closes, so
//! that the app keeps running without one.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;

use fontdb::Database;
use rune::{App, AppHandle, CloseResponse, QuitResponse, Tx, WindowPlacement, WindowSpec};
use serde::{Deserialize, Serialize};

use crate::app::{self, Next, State, report};
use crate::{cloud, disk, file, fonts, menus};

/// How far a new window is from the one it was opened from.
const STEP: f64 = 22.0;

const PLACE: &str = "Window.json";

/// What a window shows, as the others need to know it.
#[derive(Clone, PartialEq, Debug)]
pub enum Showing {
    /// An empty document that nobody touched.
    Blank,
    Untitled,
    File(PathBuf),
    Cloud(String),
}

struct Entry {
    id: u64,
    handle: AppHandle<State>,
    showing: Showing,
}

type Fonts = (Arc<Database>, Vec<String>);

thread_local! {
    static WINDOWS: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
    static FONTS: RefCell<Option<Fonts>> = const { RefCell::new(None) };
    /// Where a window was last.
    static LAST: Cell<Option<Place>> = const { Cell::new(None) };
    /// How often the hidden window still has to put the menus back.
    static BARE: Cell<u8> = const { Cell::new(0) };
}

/// This window, as part of the app.
pub struct Window {
    id: u64,
    pub handle: AppHandle<State>,
    main: bool,
    /// The generation of the document that may be lost, once the user said so.
    discard: Option<u32>,
    /// What the title bar and the menus show.
    pub shown: RefCell<Option<menus::Shown>>,
    /// What had to wait until the app runs.
    later: Later,
    alive: Arc<()>,
}

#[derive(Default)]
struct Later {
    recover: Vec<PathBuf>,
    open: Vec<PathBuf>,
}

impl State {
    /// Whether another document may take this one's place unasked.
    fn blank(&self) -> bool {
        self.path.is_none()
            && self.cloud.open.is_none()
            && !self.modal()
            && self.recovered.is_none()
            && !self.dirty()
            && self.engine.nodes().is_empty()
    }

    fn showing(&self) -> Showing {
        if let Some(id) = self.cloud.open_id() {
            Showing::Cloud(id.to_string())
        } else if let Some(path) = &self.path {
            Showing::File(real(path))
        } else if self.blank() {
            Showing::Blank
        } else {
            Showing::Untitled
        }
    }

    /// Whether nothing would be lost if this document went away, or only what
    /// the user gave up.
    pub fn settled(&self) -> bool {
        !self.dirty() || self.window.as_ref().is_some_and(|w| w.discard == Some(self.engine.doc_generation()))
    }

    pub fn visible(&self) -> bool {
        self.window.as_ref().is_none_or(|w| w.handle.is_visible())
    }
}

/// The same file has the same path, whichever way it was reached.
fn real(path: &Path) -> PathBuf {
    path.canonicalize().or_else(|_| std::path::absolute(path)).unwrap_or_else(|_| path.to_path_buf())
}

/// Makes the state part of the app.
pub fn join(s: &mut State, handle: AppHandle<State>, main: bool) {
    let id = WINDOWS.with_borrow(|w| w.iter().map(|w| w.id + 1).max().unwrap_or(0));
    WINDOWS.with_borrow_mut(|w| w.push(Entry { id, handle: handle.clone(), showing: s.showing() }));
    s.cloud.handle = Some(handle.clone());
    let (shown, later, alive) = (RefCell::default(), Later::default(), Arc::default());
    s.window = Some(Window { id, handle, main, discard: None, shown, later, alive });
}

/// Tells the other windows what this one shows now.
pub fn note(s: &State) {
    let Some(w) = &s.window else { return };
    let showing = s.showing();
    WINDOWS.with_borrow_mut(|all| {
        if let Some(e) = all.iter_mut().find(|e| e.id == w.id) {
            e.showing = showing;
        }
    });
}

/// The window that shows something.
fn find(what: &Showing) -> Option<AppHandle<State>> {
    WINDOWS.with_borrow(|w| w.iter().find(|w| w.showing == *what).map(|w| w.handle.clone()))
}

/// Does the same in all other windows.
pub fn others(s: &State, f: impl Fn(&mut State) + Clone + Send + 'static) {
    let id = s.window.as_ref().map(|w| w.id);
    WINDOWS.with_borrow(|w| {
        for w in w.iter().filter(|w| Some(w.id) != id) {
            let f = f.clone();
            w.handle.update(move |s, _| f(s));
        }
    });
}

// ----- opening -----

/// Shows a document in this window if it is free, and otherwise in a new one.
fn show(s: &mut State, fill: impl FnOnce(&mut State) -> Result<(), String>) {
    if !s.blank() {
        return spawn(s, fill);
    }
    let filled = fill(s);
    report(s, filled);
    note(s);
    if let Some(w) = s.window.as_ref().filter(|w| !w.handle.is_visible()) {
        w.handle.open();
    }
}

/// Cmd+N always gives a window, unless there was none.
pub fn new(s: &mut State) {
    if s.visible() { spawn(s, |_| Ok(())) } else { show(s, |_| Ok(())) }
}

/// Opens files, each in its own window. One that is open already comes to
/// the front.
pub fn open(s: &mut State, paths: &[PathBuf]) {
    for path in paths {
        let there = Showing::File(real(path));
        if let Some(window) = find(&there) {
            window.open();
        } else if let Some(window) = (!s.blank()).then(|| find(&Showing::Blank)).flatten() {
            // Some other window is still empty.
            WINDOWS.with_borrow_mut(|w| {
                if let Some(e) = w.iter_mut().find(|w| w.showing == Showing::Blank) {
                    e.showing = there;
                }
            });
            let path = path.clone();
            window.update(move |s, _| {
                show(s, |s| s.open(&path));
                note(s);
            });
        } else {
            show(s, |s| s.open(path));
        }
    }
}

pub fn open_cloud(s: &mut State, id: String) {
    match find(&Showing::Cloud(id.clone())) {
        Some(window) => {
            s.cloud.dialog = None;
            window.open();
        }
        None => elsewhere(s, move |s| cloud::open(s, &id)),
    }
}

pub fn new_cloud(s: &mut State) {
    elsewhere(s, |s| cloud::create(s, "Untitled", true));
}

/// Starts something from the list of cloud files, which closes, in a window
/// that is free for it.
fn elsewhere(s: &mut State, start: impl FnOnce(&mut State) + Send + 'static) {
    let list = s.cloud.dialog.take();
    if s.blank() {
        s.cloud.dialog = list;
        return start(s);
    }
    spawn(s, |_| Ok(()));
    if let Some(window) = WINDOWS.with_borrow(|w| w.last().map(|w| w.handle.clone())) {
        window.update(move |s, _| start(s));
    }
}

/// Opens a window next to this one, unless its document can't be shown.
fn spawn(s: &mut State, fill: impl FnOnce(&mut State) -> Result<(), String>) {
    let mut new = State::new();
    new.data.clone_from(&s.data);
    new.canvas = s.canvas;
    new.cloud = s.cloud.beside();
    if let Some(fonts) = FONTS.with_borrow(Clone::clone) {
        use_fonts(&mut new, fonts);
    }
    let filled = fill(&mut new);
    if report(s, filled).is_none() {
        return;
    }
    if let Some(q) = new.pages.front_mut() {
        q.alone = true;
    }
    keep_backup(&mut new);
    let app = crate::build();
    join(&mut new, app.handle(), false);
    let Some(w) = &new.window else { return };
    in_background(w.handle.clone(), Arc::downgrade(&w.alive));
    let key = format!("document-{}", w.id);
    let app = placed(app, LAST.get().map(Place::next)).init(move || new);
    rune::open_window(WindowSpec::from_app(key, app));
}

// ----- starting -----

/// The first window.
pub fn run() {
    let mut app = crate::build();
    if !rune::is_headless() {
        let handle = app.handle();
        let last = file::data_dir().and_then(|d| Place::read(&d));
        LAST.set(last);
        app = placed(app, last).init(move || first(handle));
        if cfg!(target_os = "macos") {
            app = app.keep_running();
        }
        let handle = app.handle();
        // Without a thread the bundled font still works.
        let _ = rune::task::spawn("fonts", move || {
            let fonts = fonts::scan();
            handle.update(move |s, _| {
                FONTS.set(Some(fonts.clone()));
                others(s, { let fonts = fonts.clone(); move |s| use_fonts(s, fonts.clone()) });
                use_fonts(s, fonts);
            });
        });
    }
    app.run();
}

fn first(handle: AppHandle<State>) -> State {
    let mut s = State::new();
    s.data = file::data_dir();
    let mut lost = s.data.as_ref().map(|d| file::orphans(&d.join("Backups"))).unwrap_or_default();
    if !lost.is_empty() {
        let recovered = s.recover(lost.remove(0));
        report(&mut s, recovered);
    }
    keep_backup(&mut s);
    let mut named: Vec<PathBuf> =
        std::env::args_os().skip(1).map(PathBuf::from).filter(|p| app::can_open(p)).collect();
    // Recovered work comes first; the named files get windows of their own.
    if !named.is_empty() && s.blank() {
        let opened = s.open(&named.remove(0));
        report(&mut s, opened);
    }
    join(&mut s, handle.clone(), true);
    handle.update(|s, _| ready(s));
    let data = s.data.clone();
    cloud::start(&mut s, handle, data);
    if let Some(w) = &mut s.window {
        w.later = Later { recover: lost, open: named };
        in_background(w.handle.clone(), Arc::downgrade(&w.alive));
    }
    s
}

/// Opens the other windows once the first one is there.
fn ready(s: &mut State) {
    let Some(w) = &mut s.window else { return };
    let later = std::mem::take(&mut w.later);
    for lost in later.recover {
        spawn(s, |s| s.recover(lost));
    }
    open(s, &later.open);
}

fn use_fonts(s: &mut State, (db, names): Fonts) {
    s.cache.borrow_mut().type_.set_source(Box::new(fonts::SystemFonts::new(db)));
    s.families = names;
}

fn keep_backup(s: &mut State) {
    let Some(dir) = s.data.as_ref().map(|d| d.join("Backups")) else { return };
    match file::Backup::new(&dir) {
        Ok(b) => s.backup = Some(b),
        Err(e) => s.notice = Some(format!("Ligma can't keep backups while you work: {e}. Save often.")),
    }
}

/// Keeps cloud files in step a few times a second, and copies unsaved work to
/// a safe place every few seconds, until the window is gone.
fn in_background(handle: AppHandle<State>, alive: Weak<()>) {
    let _ = rune::task::spawn("sync", move || {
        for turn in 1u32.. {
            std::thread::sleep(Duration::from_millis(400));
            if alive.strong_count() == 0 {
                return;
            }
            handle.update_if(move |s: &mut State, tx| {
                if turn.is_multiple_of(5) {
                    disk::check(s);
                }
                if turn.is_multiple_of(10)
                    && let Some(job) = s.backup_due()
                {
                    let _ = rune::task::spawn("backup", move || job.write());
                }
                if BARE.get() > 0 && s.window.as_ref().is_some_and(|w| w.main) && !s.visible() {
                    BARE.set(BARE.get() - 1);
                    menus::replace(s);
                }
                cloud::tick(s, tx)
            });
        }
    });
}

// ----- closing -----

/// Closes the window. The user agreed to lose what isn't saved.
pub fn close(s: &mut State, tx: &mut Tx) {
    s.forget_backups();
    give_up(s);
    tx.close_window();
}

/// Goes on with quitting: every window that still has something to ask or to
/// send gets its turn.
pub fn quit(s: &mut State, tx: &mut Tx) {
    give_up(s);
    tx.request_quit();
}

fn give_up(s: &mut State) {
    let now = s.engine.doc_generation();
    if let Some(w) = &mut s.window {
        w.discard = Some(now);
    }
}

/// The app stays, and so does everything that was given up on the way out.
pub fn stay(s: &mut State) {
    let stay = |s: &mut State| {
        if let Some(w) = &mut s.window {
            w.discard = None;
        }
    };
    stay(s);
    others(s, stay);
}

pub fn on_close_request(s: &mut State, _: &mut Tx) -> CloseResponse {
    if app::ready(s, &Next::Close) { CloseResponse::Close } else { CloseResponse::Defer }
}

pub fn on_quit_request(s: &mut State, _: &mut Tx) -> QuitResponse {
    s.settle();
    if s.settled() || app::ready(s, &Next::Quit) { QuitResponse::Quit } else { QuitResponse::Defer }
}

pub fn on_quit(s: &mut State, _: &mut Tx) {
    remember_place(s);
    if s.settled() {
        s.forget_backups();
    }
}

pub fn on_close(s: &mut State, _: &mut Tx) {
    remember_place(s);
    if rune::quitting() {
        return;
    }
    if s.settled() {
        // The first window comes back empty.
        s.clear();
    }
    let Some(w) = &mut s.window else { return };
    w.discard = None;
    if w.main && cfg!(target_os = "macos") {
        note(s);
    } else {
        let id = w.id;
        WINDOWS.with_borrow_mut(|all| all.retain(|e| e.id != id));
        // A window takes its menus along.
        BARE.set(3);
    }
}

// ----- where windows go -----

/// A window's place on the desktop, as it is kept on disk.
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Debug)]
struct Place {
    position: (i32, i32),
    size: (u32, u32),
    scale: f64,
    maximized: bool,
    /// The part of the display that windows can use: corner and size.
    #[serde(default)]
    room: Option<((i32, i32), (u32, u32))>,
}

impl Place {
    fn read(dir: &Path) -> Option<Place> {
        serde_json::from_slice(&std::fs::read(dir.join(PLACE)).ok()?).ok()
    }

    /// Where the next window goes: a step down and to the right, or back at
    /// the top once there is no room left.
    fn next(self) -> Place {
        let step = (STEP * self.scale) as i32;
        let (x, y) = (self.position.0 + step, self.position.1 + step);
        let fits = |((left, top), (w, h)): ((i32, i32), (u32, u32))| {
            x + self.size.0 as i32 <= left + w as i32 && y + self.size.1 as i32 <= top + h as i32
        };
        let position = match self.room {
            Some(room) if !fits(room) => (room.0.0 + step, room.0.1 + step),
            _ => (x, y),
        };
        Place { position, maximized: false, ..self }
    }
}

fn placed(app: App<State>, place: Option<Place>) -> App<State> {
    let Some(p) = place else { return app };
    app.window_placement(WindowPlacement {
        position: p.position,
        content_position: p.position,
        content_size: p.size,
        scale: p.scale,
        maximized: p.maximized,
        ..WindowPlacement::default()
    })
}

pub fn on_placement(_: &mut State, p: WindowPlacement, _: &mut Tx) -> bool {
    if !p.minimized && !p.full_screen {
        let maximized = p.maximized;
        // A maximized window keeps the size it returns to.
        let kept = LAST.get().filter(|_| maximized);
        let (position, size) = kept.map_or((p.position, p.content_size), |k| (k.position, k.size));
        LAST.set(Some(Place { position, size, scale: p.scale, maximized, room: p.work_area }));
    }
    false
}

fn remember_place(s: &State) {
    // The next launch starts with a window like this one. If that can't be
    // kept, it starts with one like any other.
    if let (Some(dir), Some(Ok(json))) = (&s.data, LAST.get().map(|p| serde_json::to_vec(&p))) {
        let _ = file::write(&dir.join(PLACE), &json);
    }
}

#[cfg(test)]
pub fn leave_all() {
    WINDOWS.with_borrow_mut(Vec::clear);
}

#[cfg(test)]
pub fn all() -> Vec<Showing> {
    WINDOWS.with_borrow(|w| w.iter().map(|w| w.showing.clone()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_step_down_until_there_is_no_room() {
        let room = Some(((0, 50), (3000, 1800)));
        let p = Place { position: (100, 100), size: (2000, 1600), scale: 2.0, maximized: true, room };
        assert_eq!(p.next(), Place { position: (144, 144), maximized: false, ..p });
        assert_eq!(p.next().next().next().position, (232, 232));
        let low = Place { position: (100, 240), ..p };
        assert_eq!(low.next().position, (44, 94), "back at the top");
        assert_eq!(Place { room: None, ..low }.next().position, (144, 284));
    }
}
