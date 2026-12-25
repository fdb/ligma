//! Cloud files: an optional account, and the files that belong to it. An
//! open cloud file is kept on this computer first and on the server next, so
//! it can be worked on without a connection. Without an account, none of
//! this does anything.

mod api;
mod signin;
mod store;
mod sync;
#[cfg(test)]
mod tests;
mod view;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ligma_editor::Update;
use rune::credentials::Credentials;
use rune::{AppHandle, TextEdit, Tx};

use crate::app::{Next, Prompt, State, go};
use crate::{file, windows};
use api::{Client, Fail, Meta, Role, Saved, User};
use signin::{Attempt, Outcome};
use store::{Entry, Here, Shelf};
use sync::{Doc, Sent, Theirs, Trouble};

pub use view::{conflicts, dialog, status_label};

const SERVER: &str = "https://ligma.enigmeta.com";
/// What a file without contents is on the server.
const EMPTY: &str = r#"{"nodes":[],"next_id":1}"#;

/// Changes are sent once nothing changed for this long,
const PAUSE: Duration = Duration::from_millis(1500);
/// or when the oldest of them has waited this long.
const LONGEST: Duration = Duration::from_secs(8);
/// How often to ask whether someone else saved.
const CHECK: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_secs(2);
const MAX_RETRY: Duration = Duration::from_secs(30);
/// How often files that aren't open try to send what they still have.
const SWEEP: Duration = Duration::from_secs(60);
/// Quitting waits this long for the last save. What isn't sent by then is
/// sent the next time.
const GOODBYE: Duration = Duration::from_secs(5);

pub struct Cloud {
    server: String,
    /// Where this server's files are kept, if anywhere.
    root: Option<PathBuf>,
    pub handle: Option<AppHandle<State>>,
    user: Option<User>,
    /// Set while there is a session to use.
    client: Option<Client>,
    /// The sign-in going on in the browser.
    signing: Option<Arc<AtomicBool>>,
    files: Vec<Listed>,
    /// Whether the list is what the server says, or only what is known here.
    listed: bool,
    pub dialog: Option<Dialog>,
    pub open: Option<Open>,
    /// Counts the files asked for, so that a late answer is recognized.
    asked: u64,
    waiting: Option<Waiting>,
    finishing: Option<(Next, Instant)>,
    swept: Option<Instant>,
    sweeping: bool,
}

#[derive(Clone)]
struct Listed {
    meta: Meta,
    here: Here,
}

pub enum Dialog {
    Files,
    /// Naming a new or an open cloud file.
    Name { edit: TextEdit, rename: bool },
}

/// What the window can't go on without.
#[derive(Clone, Copy, PartialEq)]
enum Waiting {
    Opening,
    Creating,
}

/// The cloud file in the window.
pub struct Open {
    doc: Arc<Doc>,
    name: String,
    role: Role,
    /// What the changes here started from.
    base: Saved,
    /// Counts the states of the document that were kept.
    seq: u64,
    /// The document generation that was kept last.
    drafted: u32,
    /// The generation seen last, when it came, and when the first change
    /// that isn't sent yet came.
    seen: u32,
    changed: Instant,
    since: Option<Instant>,
    /// Something is on its way to or from the server.
    busy: bool,
    theirs: Option<Theirs>,
    trouble: Option<Stuck>,
    /// A save failed since the last one that worked, so this is offline work.
    offline_work: bool,
    next_try: Instant,
    wait: Duration,
    fetching: bool,
    /// Pictures that the server doesn't have either.
    lost: HashSet<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum Stuck {
    Offline,
    SignIn,
    Refused(u16),
    /// A newer Ligma saved this file.
    Outdated,
    Disk(String),
}

impl Open {
    fn new(doc: Doc, base: Saved, generation: u32) -> Open {
        let (name, role) = {
            let entry = doc.entry();
            (entry.name().to_string(), entry.role())
        };
        let now = Instant::now();
        Open {
            doc: Arc::new(doc),
            name,
            role,
            base,
            seq: 0,
            drafted: generation,
            seen: generation,
            changed: now,
            since: None,
            busy: false,
            theirs: None,
            trouble: None,
            offline_work: false,
            next_try: now,
            wait: RETRY,
            fetching: false,
            lost: HashSet::new(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Notes what went wrong, and when to try again.
    fn failed(&mut self, trouble: Trouble, now: Instant) {
        self.trouble = Some(match trouble {
            Trouble::Net(Fail::Offline) => Stuck::Offline,
            Trouble::Net(Fail::SignIn) => Stuck::SignIn,
            Trouble::Net(Fail::Refused(status)) => Stuck::Refused(status),
            Trouble::Disk(e) => Stuck::Disk(e),
        });
        self.next_try = now + self.wait;
        self.wait = (self.wait * 2).min(MAX_RETRY);
    }

    fn worked(&mut self, now: Instant) {
        self.trouble = None;
        self.wait = RETRY;
        self.next_try = now + CHECK;
    }
}

impl Cloud {
    pub fn new() -> Cloud {
        Cloud {
            server: SERVER.to_string(),
            root: None,
            handle: None,
            user: None,
            client: None,
            signing: None,
            files: Vec::new(),
            listed: false,
            dialog: None,
            open: None,
            asked: 0,
            waiting: None,
            finishing: None,
            swept: None,
            sweeping: false,
        }
    }

    /// The same account for another window.
    pub fn beside(&self) -> Cloud {
        Cloud {
            server: self.server.clone(),
            root: self.root.clone(),
            user: self.user.clone(),
            client: self.client.clone(),
            files: self.files.clone(),
            listed: self.listed,
            ..Cloud::new()
        }
    }

    /// Which cloud file is in the window.
    pub fn open_id(&self) -> Option<&str> {
        self.open.as_ref().map(|o| o.doc.id.as_str())
    }

    fn shelf(&self) -> Option<Shelf> {
        Some(Shelf::new(self.root.as_ref()?, self.user.as_ref()?))
    }

    /// Whether the window is behind a question or a wait of ours.
    pub fn modal(&self) -> bool {
        self.dialog.is_some() || self.waiting.is_some() || self.finishing.is_some()
    }

    /// Whether the open file may only be looked at.
    pub fn read_only(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.role == Role::View)
    }

    /// Runs `work` on a thread and `then` with its result in the window.
    fn job<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(&mut State, T, &mut Tx) + Send + 'static,
    ) {
        let Some(handle) = self.handle.clone() else { return };
        // The system has no threads left only when much more is wrong.
        let _ = rune::task::spawn("cloud", move || {
            let result = work();
            handle.update(move |s, tx| then(s, result, tx));
        });
    }

    fn keychain(&self) -> String {
        format!("com.enigmeta.ligma ({})", self.server.trim_start_matches("https://"))
    }
}

/// Runs `then` on the open file, unless it isn't `doc` anymore.
fn with_open(s: &mut State, doc: &Arc<Doc>, then: impl FnOnce(&mut State)) {
    if s.cloud.open.as_ref().is_some_and(|o| Arc::ptr_eq(&o.doc, doc)) {
        then(s);
    }
}

fn plural(n: usize, one: &str, more: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {more}") }
}

// ----- the account -----

/// Picks up the account of the last session. `data` is where the app keeps
/// its own files.
pub fn start(s: &mut State, handle: AppHandle<State>, data: Option<PathBuf>) {
    if let Ok(server) = std::env::var("LIGMA_SERVER") {
        s.cloud.server = server.trim_end_matches('/').to_string();
    }
    let host = s.cloud.server.split("://").last().unwrap_or_default().replace([':', '/'], "-");
    s.cloud.root = data.map(|d| d.join("Cloud").join(host));
    s.cloud.handle = Some(handle);
    s.cloud.user = s.cloud.root.as_deref().and_then(store::account);
    if s.cloud.user.is_none() {
        return;
    }
    // The system may ask before it hands over the token, so not here.
    let service = s.cloud.keychain();
    let read = move || Credentials::system().read(&service).ok().flatten();
    s.cloud.job(read, |s, found, _| {
        let token = found.and_then(|c| String::from_utf8(c.secret().to_vec()).ok());
        if let Some(token) = token.filter(|_| s.cloud.client.is_none() && s.cloud.user.is_some()) {
            connect(s, &token);
            // Windows that opened before the keychain answered.
            windows::others(s, move |s| connect(s, &token));
        }
    });
}

fn connect(s: &mut State, token: &str) {
    s.cloud.client = Some(Client::new(&s.cloud.server, token));
    s.cloud.swept = None;
    if let Some(o) = &mut s.cloud.open {
        o.trouble = None;
        o.next_try = Instant::now();
    }
    if s.cloud.dialog.is_some() {
        refresh_list(s);
    }
}

/// The server doesn't know our session anymore.
fn expired(s: &mut State) {
    s.cloud.client = None;
}

pub fn sign_in(s: &mut State, tx: &mut Tx) {
    if s.cloud.signing.is_some() {
        return;
    }
    let started = Attempt::new().and_then(|a| Ok((a.url(&s.cloud.server)?, a)));
    let (url, attempt) = match started {
        Ok(started) => started,
        Err(e) => {
            s.notice = Some(format!("Sign-in can't start: {e}."));
            return;
        }
    };
    if tx.open_url_redacted(&url).is_err() {
        s.notice = Some("Your browser can't be opened to sign in.".into());
        return;
    }
    let cancel = attempt.cancel.clone();
    s.cloud.signing = Some(cancel.clone());
    let (client, service) = (Client::new(&s.cloud.server, ""), s.cloud.keychain());
    let work = move || {
        let code = match attempt.wait() {
            Outcome::Code(code) => code,
            Outcome::Cancelled => return Ok(None),
            Outcome::Failed => return Err("Google sign-in didn't work. Try again.".to_string()),
        };
        let (token, user) = client.sign_in(&code, &attempt.verifier).map_err(|f| match f {
            Fail::Offline => "Sign-in didn't finish because the server can't be reached. Try again.".to_string(),
            _ => "Sign-in took too long. Try again.".to_string(),
        })?;
        if attempt.cancel.load(Ordering::Relaxed) {
            let _ = client.with_token(&token).sign_out();
            return Ok(None);
        }
        let kept = Credentials::system().write(&service, &user.email, token.as_bytes());
        Ok(Some((token, user, kept)))
    };
    s.cloud.job(work, move |s, result, _| {
        if s.cloud.signing.as_ref().is_some_and(|c| Arc::ptr_eq(c, &cancel)) {
            s.cloud.signing = None;
        }
        match result {
            Err(e) => s.notice = Some(e),
            Ok(None) => {}
            Ok(Some((token, user, kept))) => {
                windows::others(s, { let (token, user) = (token.clone(), user.clone()); move |s| signed_in(s, &token, user.clone()) });
                signed_in(s, &token, user);
                if let Err(e) = kept {
                    s.notice = Some(format!("You are signed in until you quit, but not after that: {e}."));
                }
                if let Some(handle) = &s.cloud.handle {
                    handle.open();
                }
            }
        }
    });
}

pub fn cancel_sign_in(s: &mut State) {
    if let Some(cancel) = s.cloud.signing.take() {
        cancel.store(true, Ordering::Relaxed);
    }
}

fn signed_in(s: &mut State, token: &str, user: User) {
    if s.cloud.user.as_ref().is_some_and(|u| u.id != user.id) {
        // The open file belongs to the other account.
        close(s);
        s.cloud.files.clear();
    }
    if let Some(root) = &s.cloud.root
        && let Err(e) = store::remember_account(root, Some(&user))
    {
        s.notice = Some(format!("Ligma can't keep your account: {e}."));
    }
    s.cloud.user = Some(user);
    connect(s, token);
}

/// Closes the open cloud file and leaves an empty document.
fn close(s: &mut State) {
    if s.cloud.open.is_some() {
        s.settle();
        let kept = keep(s);
        crate::app::report(s, kept);
        s.clear();
    }
}

pub fn sign_out(s: &mut State) {
    cancel_sign_in(s);
    s.settle();
    if let Err(e) = keep(s) {
        // Without a place to put the changes, signing out would lose them.
        s.notice = Some(e);
        return;
    }
    let open = s.cloud.open.take().map(|o| o.doc);
    if open.is_some() {
        s.clear();
    }
    windows::others(s, leave_account);
    let (client, shelf) = (s.cloud.client.take(), s.cloud.shelf());
    let (root, service) = (s.cloud.root.clone(), s.cloud.keychain());
    s.cloud.user = None;
    s.cloud.files.clear();
    s.cloud.listed = false;
    s.cloud.dialog = None;
    let work = move || {
        if let Some(client) = client {
            if let Some(doc) = open {
                let _ = doc.push(&client);
            }
            // So do the last changes of the other windows.
            let start = Instant::now();
            while shelf.as_ref().is_some_and(Shelf::busy) && start.elapsed() < GOODBYE {
                std::thread::sleep(Duration::from_millis(50));
            }
            // Offline, the session ends by itself after a while; its token
            // is gone from here either way.
            let _ = client.sign_out();
        }
        let gone = Credentials::system().delete(&service);
        if let Some(root) = root {
            let _ = store::remember_account(&root, None);
        }
        (shelf.map_or(0, |s| s.clear()), gone.err())
    };
    s.cloud.job(work, |s, (left, error), _| {
        if let Some(e) = error {
            s.notice = Some(format!("You are signed out, but the keychain still holds your session: {e}."));
        } else if left > 0 {
            let files = plural(left, "file has", "files have");
            s.notice = Some(format!(
                "You are signed out. {files} changes that aren't in the cloud yet. They stay on this computer and are sent when you sign in again."
            ));
        }
    });
}

/// Another window signed out.
fn leave_account(s: &mut State) {
    cancel_sign_in(s);
    s.settle();
    let kept = keep(s);
    if crate::app::report(s, kept).is_none() {
        // The changes are only here, so they go on as a document of its own.
        s.cloud.open = None;
    } else if s.cloud.open.is_some() {
        s.clear();
    }
    s.cloud = Cloud { client: None, user: None, files: Vec::new(), listed: false, handle: s.cloud.handle.take(), ..s.cloud.beside() };
}

// ----- the list of files -----

pub fn show_files(s: &mut State) {
    s.cloud.dialog = Some(Dialog::Files);
    if let Some(shelf) = s.cloud.shelf()
        && s.cloud.files.is_empty()
    {
        s.cloud.files = listed(&shelf, shelf.list());
    }
    refresh_list(s);
}

fn listed(shelf: &Shelf, list: Vec<Meta>) -> Vec<Listed> {
    let known: HashSet<&str> = list.iter().map(|m| m.id.as_str()).collect();
    // Work that wasn't sent shows up even if the server doesn't list the
    // file anymore.
    let ids = shelf.ids().into_iter().filter(|id| !known.contains(id.as_str()) && shelf.here(id).waiting);
    let more: Vec<Meta> = ids.filter_map(|id| shelf.meta(&id)).collect();
    more.into_iter().chain(list).map(|meta| Listed { here: shelf.here(&meta.id), meta }).collect()
}

fn refresh_list(s: &mut State) {
    let (Some(client), Some(shelf)) = (s.cloud.client.clone(), s.cloud.shelf()) else { return };
    let work = move || {
        let list = client.list();
        if let Ok(list) = &list {
            shelf.keep_list(list);
        }
        let ok = list.as_ref().map(drop).map_err(Clone::clone);
        (listed(&shelf, list.unwrap_or_else(|_| shelf.list())), ok)
    };
    s.cloud.job(work, |s, (files, ok), _| {
        if s.cloud.user.is_none() {
            return;
        }
        s.cloud.files = files;
        s.cloud.listed = ok.is_ok();
        if ok == Err(Fail::SignIn) {
            expired(s);
        }
    });
}

// ----- opening and making files -----

/// Everything needed to show a cloud file.
struct Opened {
    doc: Doc,
    base: Saved,
    ours: Option<String>,
    pictures: file::Assets,
}

const NOT_HERE: &str = "This file was never opened on this computer, so it needs a connection.";

/// Reads a file from this computer if it was opened before, and otherwise
/// from the server. The open file asks for newer versions by itself.
fn fetch(client: Option<Client>, shelf: Shelf, meta: &Meta) -> Result<Opened, String> {
    let dir = shelf.file(&meta.id);
    let start = Instant::now();
    let entry = loop {
        match Entry::open(&dir) {
            Ok(entry) => break entry,
            // Closing it a moment ago may still be sending the last changes.
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if start.elapsed() > Duration::from_secs(20) {
                    return Err(format!("“{}” is open in another window of Ligma.", meta.name));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(format!("“{}” can't be opened: {e}.", meta.name)),
        }
    };
    let entry = match entry {
        Some(entry) => entry,
        None => {
            let client = client.ok_or(NOT_HERE)?;
            let loaded = client.meta(&meta.id).and_then(|m| Ok((m, client.load(&meta.id)?)));
            let (now, base) = loaded.map_err(|f| match f {
                Fail::Offline => NOT_HERE.to_string(),
                Fail::SignIn => "Sign in again to open this file.".to_string(),
                Fail::Refused(_) => format!("“{}” was deleted, or isn't shared with you anymore.", meta.name),
            })?;
            Entry::create(&dir, &now.name, now.role, &base)
                .map_err(|e| format!("“{}” can't be kept on this computer: {e}.", meta.name))?
        }
    };
    let read = || Ok::<_, std::io::Error>((entry.base()?, entry.ours()?));
    let (base, ours) = read().map_err(|e| format!("“{}” can't be opened: {e}.", meta.name))?;
    let keys = sync::pictures(ours.as_deref().unwrap_or(&base.json));
    let pictures = keys.into_iter().filter_map(|k| Some((k.clone(), shelf.read_picture(&k)?))).collect();
    Ok(Opened { doc: Doc::new(&meta.id, shelf, entry), base, ours, pictures })
}

pub fn open(s: &mut State, id: &str) {
    if s.cloud.open.as_ref().is_some_and(|o| o.doc.id == id) {
        s.cloud.dialog = None;
        return;
    }
    let Some(shelf) = s.cloud.shelf() else { return };
    let Some(meta) = s.cloud.files.iter().map(|f| &f.meta).find(|m| m.id == id).cloned() else { return };
    let client = s.cloud.client.clone();
    let asked = wait_for(s, Waiting::Opening);
    s.cloud.job(move || fetch(client, shelf, &meta), move |s, result, _| {
        if !arrived(s, asked) {
            return;
        }
        let shown = result.and_then(|o| show(s, o));
        if crate::app::report(s, shown).is_some() {
            s.cloud.dialog = None;
        }
    });
}

fn wait_for(s: &mut State, what: Waiting) -> u64 {
    s.notice = None;
    s.cloud.waiting = Some(what);
    s.cloud.asked += 1;
    s.cloud.asked
}

/// Whether an answer is still wanted.
fn arrived(s: &mut State, asked: u64) -> bool {
    let wanted = s.cloud.asked == asked && s.cloud.waiting.is_some();
    if wanted {
        s.cloud.waiting = None;
    }
    wanted
}

pub fn stop_waiting(s: &mut State) {
    s.cloud.waiting = None;
}

fn show(s: &mut State, o: Opened) -> Result<(), String> {
    let changed = o.ours.is_some();
    let json = o.ours.unwrap_or_else(|| o.base.json.clone());
    s.load(file::Loaded { json, assets: o.pictures, original: None })?;
    attach(s, o.doc, o.base);
    if changed {
        // These changes were made in an earlier session.
        s.saved = s.saved.wrapping_sub(1);
        if let Some(o) = &mut s.cloud.open {
            o.offline_work = true;
        }
    }
    Ok(())
}

/// Makes the document in the window a cloud file.
fn attach(s: &mut State, doc: Doc, base: Saved) {
    s.path = None;
    s.cloud.open = Some(Open::new(doc, base, s.engine.doc_generation()));
    apply_role(s);
}

fn apply_role(s: &mut State) {
    if s.cloud.read_only() {
        s.settle();
        s.engine.clear_selection();
        s.engine.set_tool("hand");
    } else if s.engine.tool() == "hand" && s.space.is_none() {
        s.engine.set_tool("select");
    }
}

/// Puts the document in the window, or an empty one, in the cloud.
pub fn create(s: &mut State, name: &str, blank: bool) {
    let (Some(client), Some(shelf)) = (s.cloud.client.clone(), s.cloud.shelf()) else { return };
    let name = match name.trim() {
        "" => "Untitled".to_string(),
        name => name.chars().take(120).collect(),
    };
    let asked = wait_for(s, Waiting::Creating);
    let work = move || {
        let id = client.create(&name).map_err(|f| match f {
            Fail::SignIn => "Sign in again to put this file in the cloud.",
            Fail::Offline => "The cloud can't be reached. Try again when you have a connection.",
            Fail::Refused(_) => "The cloud didn't accept this file.",
        })?;
        let base = Saved { version: 0, json: EMPTY.to_string() };
        let entry = Entry::create(&shelf.file(&id), &name, Role::Owner, &base)
            .map_err(|e| format!("The file can't be kept on this computer: {e}."))?;
        Ok::<_, String>((Doc::new(&id, shelf, entry), base))
    };
    s.cloud.job(work, move |s, result, _| {
        if !arrived(s, asked) {
            return;
        }
        let Some((doc, base)) = crate::app::report(s, result) else { return };
        if blank {
            s.clear();
            attach(s, doc, base);
        } else {
            s.settle();
            let local = s.path.take();
            attach(s, doc, base);
            s.saved = s.engine.doc_generation().wrapping_sub(1);
            // The crash backup goes once the document is safe elsewhere.
            let kept = keep(s);
            if crate::app::report(s, kept).is_some() {
                s.forget_backups();
            }
            if let Some(path) = local {
                s.notice = Some(format!(
                    "You are now working in the cloud. “{}” on this computer stays as you last saved it.",
                    file::name(&path)
                ));
            }
        }
        s.cloud.dialog = None;
    });
}

/// Asks for a name: for a cloud file made of this document, or a new name
/// for the open one.
pub fn ask_name(s: &mut State, tx: &mut Tx) {
    if s.cloud.client.is_none() {
        // This is where signing in starts.
        return show_files(s);
    }
    let name = s.title();
    let mut edit = TextEdit::new(name.clone());
    edit.set_selection(0, name.len());
    s.cloud.dialog = Some(Dialog::Name { edit, rename: s.cloud.open.is_some() });
    tx.focus("cloud-name", false);
}

pub fn named(s: &mut State) {
    let Some(Dialog::Name { edit, rename }) = &s.cloud.dialog else { return };
    let (name, rename) = (edit.text.trim().to_string(), *rename);
    if !rename {
        return create(s, &name, false);
    }
    s.cloud.dialog = None;
    let (Some(client), Some(o)) = (s.cloud.client.clone(), &s.cloud.open) else { return };
    if name.is_empty() || name == o.name {
        return;
    }
    let (doc, id) = (o.doc.clone(), o.doc.id.clone());
    s.cloud.job(move || (client.rename(&id, &name), name), move |s, (result, name), _| {
        with_open(s, &doc, |s| match result {
            Ok(()) => described(s, name, None),
            Err(Fail::Offline) => s.notice = Some("The file can't be renamed without a connection.".into()),
            Err(_) => s.notice = Some("You can't rename this file.".into()),
        });
    });
}

/// The server's name for the open file, and what may be done with it.
fn described(s: &mut State, name: String, role: Option<Role>) {
    let Some(o) = &mut s.cloud.open else { return };
    let role = role.unwrap_or(o.role);
    if o.name == name && o.role == role {
        return;
    }
    let was = std::mem::replace(&mut o.role, role);
    o.name.clone_from(&name);
    let doc = o.doc.clone();
    s.cloud.job(move || doc.entry().describe(&name, role), |_, _, _| {});
    if (was == Role::View) != (role == Role::View) {
        apply_role(s);
        s.notice = Some(match (role, s.dirty()) {
            (Role::View, true) => {
                "You can only look at this file now. Your last changes weren't sent. Use Save As to keep them.".into()
            }
            (Role::View, false) => "You can only look at this file now.".into(),
            _ => "You can edit this file now.".into(),
        });
    }
}

/// Opens the file's page, which is where sharing it happens.
pub fn show_in_browser(s: &mut State, tx: &mut Tx) {
    let Some(o) = &s.cloud.open else { return };
    if tx.open_url(&format!("{}/d/{}", s.cloud.server, o.doc.id)).is_err() {
        s.notice = Some("Your browser can't be opened.".into());
    }
}

// ----- keeping the open file in step -----

/// The document as it is now, with the pictures it uses.
fn snapshot(s: &mut State) -> Option<(Arc<Doc>, u64, String, file::Assets)> {
    let pictures = s.cache.borrow().images.used(&s.engine.image_keys());
    let o = s.cloud.open.as_mut()?;
    o.seq += 1;
    o.drafted = s.engine.doc_generation();
    Some((o.doc.clone(), o.seq, s.engine.to_json(), pictures))
}

fn draft(doc: &Doc, seq: u64, json: &str, pictures: &file::Assets) -> Result<(), String> {
    // Pictures first: a document is never kept without them.
    let kept = doc.shelf.keep_pictures(pictures).and_then(|()| doc.entry().draft(seq, json));
    kept.map_err(|e| format!("Your changes can't be kept on this computer: {e}."))
}

/// Keeps unsent changes on this computer, before the window moves on.
pub fn keep(s: &mut State) -> Result<(), String> {
    if !s.dirty() {
        return Ok(());
    }
    match snapshot(s) {
        Some((doc, seq, json, pictures)) => draft(&doc, seq, &json, &pictures),
        None => Ok(()),
    }
}

/// Lets go of the open file. What it still has to send goes on its own.
pub fn detach(s: &mut State) {
    let Some(o) = s.cloud.open.take() else { return };
    if let Some(client) = s.cloud.client.clone() {
        let doc = o.doc;
        s.cloud.job(move || if doc.entry().waiting() { doc.push(&client) } else { Ok(()) }, |_, _, _| {});
    }
}

/// Whether the window can move on from the open cloud file right now. If
/// not, it does so by itself once the last changes are sent.
pub fn ready(s: &mut State, next: &Next) -> bool {
    if !s.dirty() {
        return true;
    }
    if let Err(e) = keep(s) {
        s.notice = Some(e);
        s.prompt = Some(Prompt(next.clone()));
        return false;
    }
    if s.cloud.read_only() {
        return true;
    }
    let connected = s.cloud.client.is_some() && s.cloud.open.as_ref().is_some_and(|o| o.trouble.is_none());
    if connected {
        s.cloud.finishing = Some((next.clone(), Instant::now() + GOODBYE));
        return false;
    }
    true
}

/// Sends changes now instead of after a pause.
pub fn save_now(s: &mut State) {
    if let Some(o) = &mut s.cloud.open {
        let now = Instant::now();
        o.next_try = now;
        o.since = now.checked_sub(LONGEST);
        sync(s, now);
    }
}

/// Called several times a second. Answers whether anything on screen changed.
pub fn tick(s: &mut State, tx: &mut Tx) -> bool {
    let now = Instant::now();
    sweep(s, now);
    let changed = sync(s, now);
    let done = |o: &Open| o.trouble.is_some() || (!o.busy && o.theirs.is_none());
    if let Some((next, until)) = s.cloud.finishing.clone() {
        let sent = !s.dirty() || s.cloud.open.as_ref().is_some_and(|o| o.trouble.is_some());
        if now >= until || (sent && s.cloud.open.as_ref().is_none_or(done)) {
            s.cloud.finishing = None;
            // What a merge brought in since is kept as well.
            let kept = keep(s);
            if let Err(e) = kept {
                s.notice = Some(e);
                s.prompt = Some(Prompt(next));
            } else {
                go(s, next, tx);
            }
            return true;
        }
    }
    changed
}

fn sync(s: &mut State, now: Instant) -> bool {
    let generation = s.engine.doc_generation();
    let dirty = s.dirty();
    let leaving = s.cloud.finishing.is_some();
    // Merging would pull the rug from under these.
    let engaged = s.typing.is_some() || s.field.is_some() || s.picker.as_ref().is_some_and(|p| p.live);
    if s.engine.dragging() {
        return false;
    }
    let client = s.cloud.client.clone();
    let Some(o) = &mut s.cloud.open else { return false };
    if o.role == Role::View && dirty {
        // Nothing to send; the draft stays.
        return false;
    }
    if o.seen != generation {
        o.seen = generation;
        o.changed = now;
    }
    if dirty {
        o.since.get_or_insert(now);
    } else {
        o.since = None;
    }
    if o.theirs.is_some() && !o.busy && !engaged {
        return merge(s, now);
    }
    let idle = !o.busy && o.theirs.is_none() && o.trouble != Some(Stuck::Outdated);
    let paused = now - o.changed >= PAUSE || o.since.is_some_and(|t| now - t >= LONGEST);
    match client.filter(|_| idle) {
        // Once a save failed, the pause until the next one counts instead.
        Some(client) if dirty && (leaving || paused && (o.trouble.is_none() || now >= o.next_try)) => {
            send(s, client);
            true
        }
        Some(client) if !dirty && now >= o.next_try => {
            check(s, client);
            false
        }
        _ => {
            if dirty && o.drafted != generation && now - o.changed >= Duration::from_millis(400) {
                if let Some((doc, seq, json, pictures)) = snapshot(s) {
                    s.cloud.job(move || draft(&doc, seq, &json, &pictures), |s, kept, _| {
                        crate::app::report(s, kept);
                    });
                }
            }
            false
        }
    }
}

fn send(s: &mut State, client: Client) {
    let generation = s.engine.doc_generation();
    let Some((doc, seq, json, pictures)) = snapshot(s) else { return };
    if let Some(o) = &mut s.cloud.open {
        o.busy = true;
        o.since = None;
    }
    let mine = doc.clone();
    let work = move || {
        let kept = draft(&doc, seq, &json, &pictures);
        (doc.send(&client, seq, &json), json, kept)
    };
    s.cloud.job(work, move |s, (result, json, kept), _| {
        with_open(s, &mine, |s| {
            crate::app::report(s, kept);
            let now = Instant::now();
            let Some(o) = &mut s.cloud.open else { return };
            o.busy = false;
            match result {
                Ok(Sent::Saved(version)) => {
                    o.worked(now);
                    o.offline_work = false;
                    o.base = Saved { version, json };
                    s.saved = generation;
                }
                Ok(Sent::Merge(theirs)) => {
                    o.worked(now);
                    o.theirs = Some(theirs);
                }
                Err(trouble) => failed(s, trouble, now),
            }
        });
    });
}

fn failed(s: &mut State, trouble: Trouble, now: Instant) {
    let dirty = s.dirty();
    if trouble == Trouble::Net(Fail::SignIn) {
        expired(s);
    }
    if let Some(o) = &mut s.cloud.open {
        o.offline_work |= dirty;
        o.failed(trouble, now);
    }
}

/// Asks whether someone else changed the file.
fn check(s: &mut State, client: Client) {
    let Some(o) = &mut s.cloud.open else { return };
    o.busy = true;
    let (doc, mine, version) = (o.doc.clone(), o.doc.clone(), o.base.version);
    let work = move || {
        let meta = client.meta(&doc.id)?;
        let theirs = if meta.current_version > version { doc.fetch(&client)? } else { None };
        // Left over from a merge while the connection was bad.
        doc.send_copies(&client)?;
        Ok::<_, Trouble>((meta, theirs))
    };
    s.cloud.job(work, move |s, result, _| {
        with_open(s, &mine, |s| {
            let now = Instant::now();
            let Some(o) = &mut s.cloud.open else { return };
            o.busy = false;
            match result {
                Ok((meta, theirs)) => {
                    o.worked(now);
                    o.theirs = theirs;
                    described(s, meta.name, Some(meta.role));
                    want_pictures(s);
                }
                Err(trouble) => failed(s, trouble, now),
            }
        });
    });
}

/// Brings the server's version into the open document.
fn merge(s: &mut State, now: Instant) -> bool {
    let conflicts = s.engine.conflict_count();
    let ours = s.dirty().then(|| s.engine.to_json());
    let Some(o) = &mut s.cloud.open else { return false };
    let Some(Theirs { base, theirs }) = o.theirs.take() else { return false };
    let result = s.engine.update(&base.json, &theirs.json);
    match result {
        Update::Busy => {
            o.theirs = Some(Theirs { base, theirs });
            return false;
        }
        Update::Unreadable => {
            o.trouble = Some(Stuck::Outdated);
            s.notice = Some(
                "A newer version of Ligma saved this file. Update the app to go on; your changes are kept on this computer."
                    .into(),
            );
            return true;
        }
        Update::Same => s.saved = s.engine.doc_generation(),
        Update::Ahead => {}
    }
    // What gets replaced goes to the history, unless nothing was lost.
    let replaced = s.engine.conflict_count() > conflicts || (o.offline_work && result != Update::Same);
    let copy = ours.filter(|_| replaced && base != theirs);
    o.base = theirs.clone();
    o.seq += 1;
    o.busy = true;
    o.drafted = s.engine.doc_generation();
    // Its result can go out at once.
    o.since = now.checked_sub(LONGEST);
    if result == Update::Same {
        o.offline_work = false;
    }
    let (doc, mine, seq) = (o.doc.clone(), o.doc.clone(), o.seq);
    let now_ours = s.dirty().then(|| s.engine.to_json());
    let client = s.cloud.client.clone();
    let work = move || {
        doc.entry().merged(seq, &theirs, now_ours.as_deref(), copy.as_deref())?;
        client.map_or(Ok(()), |c| doc.send_copies(&c))
    };
    s.cloud.job(work, move |s, result, _| {
        with_open(s, &mine, |s| {
            if let Some(o) = &mut s.cloud.open {
                o.busy = false;
            }
            if let Err(trouble) = result {
                failed(s, trouble, Instant::now());
            }
        });
    });
    s.reveal_selection();
    want_pictures(s);
    true
}

/// Gets pictures that the document uses and that aren't here yet.
fn want_pictures(s: &mut State) {
    let Some(client) = s.cloud.client.clone() else { return };
    let keys = s.engine.image_keys();
    let cache = s.cache.borrow();
    let Some(o) = &mut s.cloud.open else { return };
    let missing: Vec<String> =
        keys.into_iter().filter(|k| cache.images.bytes(k).is_none() && !o.lost.contains(k)).collect();
    drop(cache);
    if missing.is_empty() || o.fetching {
        return;
    }
    o.fetching = true;
    let (doc, mine) = (o.doc.clone(), o.doc.clone());
    let work = move || {
        let (mut found, mut lost) = (file::Assets::new(), Vec::new());
        for key in missing {
            let bytes = match doc.shelf.read_picture(&key) {
                Some(bytes) => Ok(bytes),
                None => client.picture(&key).map(Arc::from),
            };
            match bytes {
                Ok(bytes) => found.push((key, bytes)),
                Err(Fail::Refused(_)) => lost.push(key),
                Err(_) => break, // the next check tries again
            }
        }
        // Without a place to keep them they still show.
        let _ = doc.shelf.keep_pictures(&found);
        (found, lost)
    };
    s.cloud.job(work, move |s, (found, lost), _| {
        with_open(s, &mine, |s| {
            for (key, bytes) in found {
                s.cache.borrow_mut().images.insert(key, bytes);
            }
            if let Some(o) = &mut s.cloud.open {
                o.fetching = false;
                o.lost.extend(lost);
            }
        });
    });
}

/// Sends what files that aren't open still have.
fn sweep(s: &mut State, now: Instant) {
    if s.cloud.sweeping || s.cloud.swept.is_some_and(|t| now - t < SWEEP) {
        return;
    }
    let (Some(client), Some(shelf)) = (s.cloud.client.clone(), s.cloud.shelf()) else { return };
    s.cloud.sweeping = true;
    let work = move || {
        let mut sent = false;
        for id in shelf.ids() {
            if !shelf.here(&id).waiting {
                continue;
            }
            let Ok(Some(entry)) = Entry::open(&shelf.file(&id)) else { continue };
            match Doc::new(&id, shelf.clone(), entry).push(&client) {
                Ok(()) => sent = true,
                Err(Trouble::Net(Fail::Offline | Fail::SignIn)) => break,
                Err(_) => {}
            }
        }
        sent
    };
    s.cloud.job(work, |s, sent, _| {
        s.cloud.sweeping = false;
        s.cloud.swept = Some(Instant::now());
        if sent && s.cloud.dialog.is_some() {
            refresh_list(s);
        }
    });
}

/// The window came to the front: look for news right away.
pub fn focused(s: &mut State) {
    if let Some(o) = &mut s.cloud.open {
        o.next_try = Instant::now();
    }
}

/// Opens a file from the list.
fn choose(s: &mut State, id: String) {
    windows::open_cloud(s, id);
}

/// For the window's snapshots and tests, which have no server.
pub fn demo(s: &mut State, scene: &str) {
    view::demo(s, scene);
}
