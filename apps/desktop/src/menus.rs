//! What the system shows for a window: the menu bar, the Dock's menu, the
//! title bar's file and dot, and the question before work is lost.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use rune::{AppHandle, MenuItem, MessageButton, MessageDialog, MessageResult};

use crate::app::{self, Answer, COMMANDS, Cmd, GROUP_STARTS, Next, State, available, run};
use crate::{file, windows};

/// Commands that a Mac's own Edit menu already has. It hands them to the
/// window as keys, so they end up in the same place.
const STANDARD: &[Cmd] = &[Cmd::Undo, Cmd::Redo, Cmd::Cut, Cmd::Copy, Cmd::Paste, Cmd::SelectAll];

/// What the title bar and the menus depend on.
#[derive(Clone, PartialEq)]
pub struct Shown {
    title: String,
    path: Option<PathBuf>,
    edited: bool,
    visible: bool,
    /// One bit for each command that can be used.
    enabled: u128,
    recent: u32,
}

const _: () = assert!(COMMANDS.len() <= 128);

fn shown(s: &State) -> Shown {
    let visible = s.visible();
    let usable = |c: Cmd| available(s, c) && (visible || matches!(c, Cmd::New | Cmd::Open | Cmd::OpenCloud));
    let enabled = COMMANDS.iter().enumerate().filter(|(_, c)| usable(c.cmd) || app::command(c.cmd).menu == "Help");
    Shown {
        title: s.title(),
        path: s.path.clone(),
        // Cloud files are saved by themselves.
        edited: s.dirty() && s.cloud.open.is_none(),
        visible,
        enabled: enabled.fold(0, |bits, (i, _)| bits | 1 << i),
        recent: RECENT.with(Cell::get),
    }
}

/// Called whenever the window is drawn. The system hears about it right
/// after, and only when something changed.
pub fn sync(s: &State) {
    let Some(w) = &s.window else { return };
    // Menus can wait for the end of a drag.
    if s.press != app::Press::None {
        return;
    }
    let now = shown(s);
    if w.shown.borrow().as_ref() == Some(&now) {
        return;
    }
    w.shown.replace(Some(now.clone()));
    w.handle.update_if(move |s, tx| {
        windows::note(s);
        tx.set_title(now.title.clone());
        tx.set_represented_file(now.path.clone());
        tx.set_document_edited(now.edited);
        place(s, &now);
        false
    });
}

/// Puts the menus back that another window took along.
pub fn replace(s: &State) {
    place(s, &shown(s));
}

fn place(s: &State, now: &Shown) {
    if let Some(w) = &s.window {
        // Not every system has a menu bar, and the document's own menu has
        // the same commands.
        let _ = w.handle.set_menu(items(now, &recent(s)));
    }
}

fn items(now: &Shown, recent: &[PathBuf]) -> Vec<MenuItem<State>> {
    let mut items = Vec::new();
    for (i, c) in COMMANDS.iter().enumerate() {
        if cfg!(target_os = "macos") && STANDARD.contains(&c.cmd) {
            continue;
        }
        if GROUP_STARTS.contains(&c.cmd) {
            items.push(MenuItem::separator().menu(c.menu));
        }
        let cmd = c.cmd;
        // A field being typed in gets its own keys first.
        let mut item = MenuItem::with_action(c.title, move |s, tx| run(s, cmd, tx))
            .menu(c.menu)
            .enabled(now.enabled & (1 << i) != 0)
            .keys_first();
        if let Ok(keys) = c.keys.parse() {
            item = item.key_equivalent(keys);
        }
        items.push(item);
        if cmd == Cmd::OpenCloud {
            items.push(open_recent(recent).menu("File"));
        }
    }
    items.push(MenuItem::with_action("New Document", |s, tx| run(s, Cmd::New, tx)).id("dock-new").dock());
    items
}

fn open_recent(recent: &[PathBuf]) -> MenuItem<State> {
    let mut items: Vec<MenuItem<State>> = Vec::new();
    for (i, path) in recent.iter().enumerate() {
        let path = path.clone();
        // Files of the same name need their folders to tell them apart.
        let twins = recent.iter().filter(|p| file::name(p) == file::name(&path)).count() > 1;
        let folder = path.parent().and_then(|p| p.file_name()).filter(|_| twins);
        let title = match folder {
            Some(folder) => format!("{} — {}", file::name(&path), folder.to_string_lossy()),
            None => file::name(&path),
        };
        let item = MenuItem::with_action(title, move |s: &mut State, _| windows::open(s, std::slice::from_ref(&path)));
        items.push(item.id(format!("recent-{i}")));
    }
    if !items.is_empty() {
        items.push(MenuItem::separator());
    }
    let clear = MenuItem::with_action("Clear Menu", |s: &mut State, _| {
        if let Some(dir) = &s.data {
            file::forget_recent(dir);
        }
        recent_changed(None);
    });
    items.push(clear.id("recent-clear").enabled(!recent.is_empty()));
    MenuItem::submenu("Open Recent", items)
}

// ----- recent documents -----

thread_local! {
    /// Counts the changes to the recent documents.
    static RECENT: Cell<u32> = const { Cell::new(1) };
    /// The documents as they were at one of these counts.
    static KNOWN: RefCell<(u32, Vec<PathBuf>)> = const { RefCell::new((0, Vec::new())) };
}

pub fn recent(s: &State) -> Vec<PathBuf> {
    let now = RECENT.with(Cell::get);
    KNOWN.with_borrow_mut(|(at, known)| {
        if *at != now {
            *at = now;
            *known = s.data.as_deref().map(file::recent).unwrap_or_default();
        }
        known.clone()
    })
}

/// A document was opened or saved, or all of them were forgotten.
pub fn recent_changed(path: Option<&std::path::Path>) {
    RECENT.set(RECENT.get().wrapping_add(1));
    #[cfg(target_os = "macos")]
    if !cfg!(test) && !rune::is_headless() {
        mac::recent_changed(path);
    }
    let _ = path;
}

/// The Dock and the Apple menu keep a list of their own.
#[cfg(target_os = "macos")]
mod mac {
    #![allow(unsafe_code)]

    use rune_objc::foundation::{NSThread, NSURL};
    use rune_objc::{AnyObject, NSString, class, msg_send};

    pub fn recent_changed(path: Option<&std::path::Path>) {
        if !NSThread::is_main_thread() {
            return;
        }
        let none: *mut AnyObject = std::ptr::null_mut();
        let url = path.map(|p| NSURL::file_url_with_path(&NSString::from_str(&p.to_string_lossy())));
        // SAFETY: NSDocumentController is used on the main thread, with the
        // argument types it documents. It keeps its own reference to the URL.
        unsafe {
            let shared: *mut AnyObject = msg_send![class!(NSDocumentController), sharedDocumentController];
            let Some(shared) = shared.as_ref() else { return };
            match &url {
                Some(url) => {
                    let (): () = msg_send![shared, noteNewRecentDocumentURL: url.as_ptr()];
                }
                None => {
                    let (): () = msg_send![shared, clearRecentDocuments: none];
                }
            }
        }
    }
}

// ----- the question about unsaved changes -----

/// Whether the system asks, and not the window itself.
pub fn asks(s: &State) -> bool {
    cfg!(target_os = "macos") && s.window.is_some() && MessageDialog::is_supported()
}

pub fn question(s: &State, next: &Next) -> (String, &'static str) {
    let verb = match next {
        Next::Close => "closing",
        Next::Quit => "quitting",
    };
    (
        format!("Do you want to save the changes to “{}” before {verb}?", s.title()),
        "Your changes will be lost if you don't save them.",
    )
}

/// Asks about unsaved changes, once the window is at the front.
pub fn ask(handle: &AppHandle<State>) {
    handle.open();
    handle.update(|s, tx| {
        let Some(prompt) = &s.prompt else { return };
        let (question, detail) = question(s, &prompt.0);
        let dialog = MessageDialog::warning(question)
            .detail(detail)
            .button(MessageButton::default_action("Save"))
            .button(MessageButton::destructive("Don't Save"))
            .button(MessageButton::cancel("Cancel"));
        let answer = match dialog.try_show() {
            MessageResult::Clicked(0) => Answer::Save,
            MessageResult::Clicked(1) => Answer::Discard,
            _ => Answer::Cancel,
        };
        app::answer(s, answer, tx);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menus_follow_the_document() {
        let mut s = State::new();
        let titled = |s: &State, title: &str| {
            let all = items(&shown(s), &["/a/Poster.ligma".into(), "/b/Poster.ligma".into(), "/b/Logo.ligma".into()]);
            all.into_iter().find(|i| i.title() == title).unwrap()
        };
        assert!(titled(&s, "New").is_enabled() && titled(&s, "Report a Problem…").is_enabled());
        assert!(!titled(&s, "Group Selection").is_enabled() && !titled(&s, "Print…").is_enabled());
        s.engine.load_json(include_str!("../demo.json"));
        s.engine.select_all();
        assert!(titled(&s, "Group Selection").is_enabled() && titled(&s, "Print…").is_enabled());
        assert!(!titled(&s, app::command(Cmd::Reveal).title).is_enabled(), "there is no file yet");
        let recent = titled(&s, "Open Recent");
        let names: Vec<&str> = recent.children().unwrap().iter().map(|i| i.title()).collect();
        assert_eq!(names, ["Poster — a", "Poster — b", "Logo", "", "Clear Menu"]);
    }
}
