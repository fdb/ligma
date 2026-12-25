//! Keeps an open document in step with its file. Other apps, sync services
//! and people in the Finder change, move and delete files too: a move is
//! followed, a change is merged like one from the cloud, and saving never
//! replaces something that nobody has seen.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ligma_editor::Update;

use crate::app::{Press, State};
use crate::file::{self, Loaded};

/// The file of the open document, as it was last read or written.
pub struct OnDisk {
    path: PathBuf,
    /// None once the file is gone.
    seen: Option<Stamp>,
    /// The document in it, which changes made here started from.
    base: String,
    /// A version that can't be merged. It is never overwritten.
    foreign: Option<Stamp>,
    /// Something odd that may be over in a moment, such as a file that is
    /// only half written.
    odd: bool,
    looking: bool,
}

/// Tells whether a file is still the same one, with the same contents.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Stamp {
    /// The file itself, whatever its name.
    id: Option<(u64, u64)>,
    modified: Option<SystemTime>,
    size: u64,
}

impl Stamp {
    fn of(path: &Path) -> Option<Stamp> {
        let m = std::fs::metadata(path).ok().filter(std::fs::Metadata::is_file)?;
        #[cfg(unix)]
        let id = {
            use std::os::unix::fs::MetadataExt;
            Some((m.dev(), m.ino()))
        };
        #[cfg(not(unix))]
        let id = None;
        Some(Stamp { id, modified: m.modified().ok(), size: m.len() })
    }
}

/// What became of a file.
enum News {
    Moved(PathBuf),
    Gone,
    /// It has other contents, unless they can't be read.
    Changed(Stamp, Option<Loaded>),
}

/// Compares a file with what is known about it. This reads the disk.
fn look(path: &Path, seen: Option<Stamp>) -> Option<News> {
    let now = Stamp::of(path);
    match (now, seen) {
        (Some(now), _) if Some(now) == seen => None,
        (Some(now), _) => Some(News::Changed(now, file::read(path).ok())),
        (None, None) => None,
        (None, Some(old)) => {
            let to = old.id.and_then(|id| whereabouts(id, path)).filter(|p| !in_trash(p));
            Some(to.map_or(News::Gone, News::Moved))
        }
    }
}

fn in_trash(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str() == ".Trash" || c.as_os_str() == ".Trashes")
}

/// Where a file is now that isn't at `was` anymore.
fn whereabouts(id: (u64, u64), was: &Path) -> Option<PathBuf> {
    let is_it = |p: &PathBuf| Stamp::of(p).and_then(|s| s.id) == Some(id);
    #[cfg(target_os = "macos")]
    if let Some(path) = path_of(id).filter(is_it) {
        return Some(path);
    }
    // Elsewhere, and on disks that can't tell: a new name in the same folder.
    let folder = std::fs::read_dir(was.parent()?).ok()?;
    folder.flatten().map(|e| e.path()).find(is_it)
}

/// A Mac knows files by their number. Unlike keeping the file open, asking
/// this way doesn't stop anyone from ejecting the disk.
#[cfg(target_os = "macos")]
fn path_of((disk, number): (u64, u64)) -> Option<PathBuf> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStringExt;

    let file = std::fs::File::open(format!("/.vol/{disk}/{number}")).ok()?;
    let mut path = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: the file is open, and F_GETPATH writes at most PATH_MAX bytes.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, path.as_mut_ptr()) } == -1 {
        return None;
    }
    path.truncate(path.iter().position(|&b| b == 0)?);
    Some(std::ffi::OsString::from_vec(path).into())
}

/// The document's file is at `path` now and holds `base`. `seen` is from
/// before it was read, or after it was written.
pub fn settle_on(s: &mut State, path: PathBuf, seen: Option<Stamp>, base: String) {
    s.disk = Some(OnDisk { path: path.clone(), seen, base, foreign: None, odd: false, looking: false });
    s.path = Some(path);
}

pub fn stamp(path: &Path) -> Option<Stamp> {
    Stamp::of(path)
}

/// The file, as long as it is still the one of this document.
fn known(s: &mut State) -> Option<&mut OnDisk> {
    let path = s.path.as_ref()?;
    s.disk.as_mut().filter(|d| d.path == *path)
}

/// Called every other second, and when the window comes to the front. A slow
/// disk must not hold up the window, so it is asked from another thread.
pub fn check(s: &mut State) {
    let Some(handle) = s.window.as_ref().map(|w| w.handle.clone()) else { return };
    let Some(d) = known(s).filter(|d| !d.looking) else { return };
    d.looking = true;
    let (path, seen) = (d.path.clone(), d.seen);
    let started = rune::task::spawn("disk", move || {
        let news = look(&path, seen);
        handle.update_if(move |s, _| {
            // It may have been saved in the meantime, or be another document.
            let Some(d) = known(s) else { return false };
            d.looking = false;
            if d.path != path || d.seen != seen {
                return false;
            }
            match news {
                Some(news) => arrived(s, news),
                None => {
                    d.odd = false;
                    false
                }
            }
        });
    });
    if started.is_err() && let Some(d) = known(s) {
        d.looking = false;
    }
}

/// Looks right now. For tests, which have no other threads.
#[cfg(test)]
pub fn check_now(s: &mut State) {
    let news = known(s).and_then(|d| look(&d.path, d.seen));
    if let Some(news) = news {
        arrived(s, news);
    }
}

/// Whether a merge would pull the rug from under what the user is doing.
fn engaged(s: &State) -> bool {
    s.typing.is_some()
        || s.field.is_some()
        || s.picker.as_ref().is_some_and(|p| p.live)
        || s.press != Press::None
        || s.engine.dragging()
        || s.modal()
}

/// Takes in what happened to the file. Answers whether anything on screen
/// changed. What can't be handled now comes up again at the next look.
fn arrived(s: &mut State, news: News) -> bool {
    let busy = engaged(s);
    let name = s.title();
    let Some(d) = known(s) else { return false };
    match news {
        News::Moved(to) => {
            follow(s, to);
            true
        }
        News::Gone if !std::mem::replace(&mut d.odd, true) => false,
        News::Gone => {
            // Some apps save by deleting first, so this took two looks.
            d.odd = false;
            d.seen = None;
            s.saved = s.engine.doc_generation().wrapping_sub(1);
            s.notice = Some(format!("The file of “{name}” was deleted or can't be reached. Save to keep this document."));
            true
        }
        News::Changed(now, _) if d.foreign == Some(now) => false,
        News::Changed(now, Some(theirs)) if !busy => match take_in(s, now, theirs) {
            Update::Busy => false,
            Update::Unreadable => foreign(s, now),
            _ => true,
        },
        News::Changed(_, Some(_)) => false,
        News::Changed(_, None) if !std::mem::replace(&mut d.odd, true) => false,
        News::Changed(now, None) => foreign(s, now),
    }
}

fn follow(s: &mut State, to: PathBuf) {
    if let Some(d) = known(s) {
        d.path.clone_from(&to);
        d.odd = false;
        s.path = Some(to);
        s.remember();
    }
}

fn foreign(s: &mut State, now: Stamp) -> bool {
    let name = s.title();
    if let Some(d) = known(s) {
        d.foreign = Some(now);
        d.odd = false;
    }
    s.notice = Some(format!(
        "“{name}” was replaced on disk by something this version of Ligma can't read. This document stays as it is, and saving it keeps the other one as a copy."
    ));
    true
}

/// Merges the version on disk into the open document.
fn take_in(s: &mut State, now: Stamp, theirs: Loaded) -> Update {
    let name = s.title();
    let (dirty, conflicts) = (s.dirty(), s.engine.conflict_count());
    let Some(d) = known(s) else { return Update::Busy };
    let (base, was_gone) = (d.base.clone(), d.seen.is_none());
    let before = s.engine.doc_generation();
    let result = s.engine.update(&base, &theirs.json);
    if matches!(result, Update::Busy | Update::Unreadable) {
        return result;
    }
    for (key, bytes) in theirs.assets {
        s.cache.borrow_mut().images.insert(key, bytes);
    }
    if result == Update::Same {
        s.saved = s.engine.doc_generation();
        s.forget_backups();
    }
    let changed = s.engine.doc_generation() != before;
    let base = if result == Update::Same { s.engine.to_json() } else { theirs.json };
    if let Some(d) = known(s) {
        (d.seen, d.base, d.foreign, d.odd) = (Some(now), base, None, false);
    }
    if was_gone {
        s.notice = None;
    }
    if changed {
        // The list of conflicts speaks for itself.
        let clash = s.engine.conflict_count() > conflicts;
        s.notice = (!clash).then(|| match dirty {
            true => format!("“{name}” changed on disk. Those changes are merged with yours, which aren't saved yet."),
            false => format!("“{name}” changed on disk, and this is the new version."),
        });
        s.reveal_selection();
    }
    result
}

/// Makes sure that saving to `path` loses nothing, and answers where to save:
/// a file that was moved is saved where it is now.
pub fn before_saving(s: &mut State, path: PathBuf) -> Result<PathBuf, String> {
    if !s.path.as_ref().is_some_and(|p| same_place(p, &path)) {
        return Ok(path);
    }
    // A second look is for the file that was moved and changed.
    for _ in 0..2 {
        let Some(d) = known(s) else { break };
        let at = d.path.clone();
        match look(&at, d.seen) {
            None | Some(News::Gone) => return Ok(at),
            Some(News::Moved(to)) => follow(s, to),
            Some(News::Changed(now, theirs)) => {
                let merged = theirs.map(|t| take_in(s, now, t));
                if merged.is_none_or(|m| matches!(m, Update::Busy | Update::Unreadable)) {
                    let copy = set_aside(&at)?;
                    s.notice = Some(format!("The version that was on disk is kept as “{}”.", file::name(&copy)));
                }
                return Ok(at);
            }
        }
    }
    Ok(s.path.clone().unwrap_or(path))
}

/// Whether two paths name the same place, even if nothing is there: a folder
/// can be reached in several ways.
fn same_place(a: &Path, b: &Path) -> bool {
    let folder = |p: &Path| p.parent().and_then(|p| p.canonicalize().ok());
    a == b || (a.file_name() == b.file_name() && folder(a).is_some_and(|f| Some(f) == folder(b)))
}

/// Copies a file next to itself, under a name that is free.
fn set_aside(path: &Path) -> Result<PathBuf, String> {
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    let name = file::name(path);
    let copy = (1..)
        .map(|n| if n == 1 { format!("{name} (other version)") } else { format!("{name} (other version {n})") })
        .map(|n| path.with_file_name(format!("{n}.{extension}")))
        .find(|p| !p.exists())
        .unwrap_or_else(|| path.to_path_buf());
    std::fs::copy(path, &copy)
        .map_err(|e| format!("“{name}” isn't saved, because the version on disk can't be kept: {e}. Use Save As."))?;
    Ok(copy)
}
