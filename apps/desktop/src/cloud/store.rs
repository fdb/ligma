//! Cloud files on this computer: every file that was opened stays here, with
//! the changes the server doesn't have yet, so that work goes on without a
//! connection and nothing is lost when the app ends.
//!
//! One folder per file. `state.json` names the other files in it and is
//! replaced last, in one step, so a crash leaves either the old state or the
//! new one.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::api::{Meta, Role, Saved, User};
use crate::file::{self, Assets};

const STATE: &str = "state.json";
const LIST: &str = "list.json";
const ACCOUNT: &str = "account.json";

#[derive(Clone, Serialize, Deserialize)]
struct Index {
    name: String,
    role: Role,
    version: u64,
    /// Content as the server had it at `version`.
    base: String,
    /// Content with changes the server doesn't have.
    ours: Option<String>,
    /// Content that was sent on top of `base`, without hearing back.
    sent: Option<String>,
    /// Content still to be added to the version history.
    copies: Vec<String>,
    /// Counts the content files, so that names are never used twice.
    next: u64,
}

/// One cloud file on this computer. Holding it keeps other windows out.
pub struct Entry {
    dir: PathBuf,
    index: Index,
    /// The order in which changes were made, as they can arrive from
    /// different threads.
    seq: u64,
    _lock: File,
}

fn lock(dir: &Path) -> io::Result<File> {
    fs::create_dir_all(dir)?;
    let lock = File::options().create(true).truncate(false).write(true).open(dir.join("lock"))?;
    lock.try_lock()?;
    Ok(lock)
}

fn read_index(dir: &Path) -> Option<Index> {
    serde_json::from_slice(&fs::read(dir.join(STATE)).ok()?).ok()
}

impl Entry {
    /// The file as it was left here, or `None` if it never was. An error of
    /// kind `WouldBlock` means that something else is using it.
    pub fn open(dir: &Path) -> io::Result<Option<Entry>> {
        if !dir.join(STATE).exists() {
            return Ok(None);
        }
        let lock = lock(dir)?;
        let Some(index) = read_index(dir) else { return Ok(None) };
        let entry = Entry { dir: dir.to_path_buf(), index, seq: 0, _lock: lock };
        // Never open with less than what should be here.
        let readable = entry.read(&entry.index.base).is_ok() && entry.ours().is_ok();
        Ok(readable.then_some(entry))
    }

    pub fn create(dir: &Path, name: &str, role: Role, base: &Saved) -> io::Result<Entry> {
        let lock = lock(dir)?;
        let next = read_index(dir).map_or(0, |i| i.next);
        let index = Index {
            name: name.to_string(),
            role,
            version: base.version,
            base: String::new(),
            ours: None,
            sent: None,
            copies: Vec::new(),
            next,
        };
        let mut entry = Entry { dir: dir.to_path_buf(), index: index.clone(), seq: 0, _lock: lock };
        let base = entry.put(&base.json)?;
        entry.commit(Index { base, next: entry.index.next, ..index })?;
        Ok(entry)
    }

    fn read(&self, name: &str) -> io::Result<String> {
        fs::read_to_string(self.dir.join(name))
    }

    /// Writes content under a name of its own.
    fn put(&mut self, json: &str) -> io::Result<String> {
        self.index.next += 1;
        let name = format!("{}.json", self.index.next);
        file::write(&self.dir.join(&name), json.as_bytes())?;
        Ok(name)
    }

    fn commit(&mut self, index: Index) -> io::Result<()> {
        file::write(&self.dir.join(STATE), &serde_json::to_vec(&index)?)?;
        self.index = index;
        // What is no longer named is only in the way.
        let i = &self.index;
        for old in fs::read_dir(&self.dir)?.flatten() {
            let name = old.file_name().to_string_lossy().into_owned();
            let named = name == i.base || [&i.ours, &i.sent].into_iter().flatten().chain(&i.copies).any(|n| *n == name);
            if name != STATE && name != "lock" && !named {
                let _ = fs::remove_file(old.path());
            }
        }
        Ok(())
    }

    pub fn name(&self) -> &str {
        &self.index.name
    }

    pub fn role(&self) -> Role {
        self.index.role
    }

    #[cfg(test)]
    pub fn version(&self) -> u64 {
        self.index.version
    }

    pub fn base(&self) -> io::Result<Saved> {
        Ok(Saved { version: self.index.version, json: self.read(&self.index.base)? })
    }

    pub fn ours(&self) -> io::Result<Option<String>> {
        self.index.ours.as_deref().map(|n| self.read(n)).transpose()
    }

    /// What was sent without hearing back.
    pub fn sent(&self) -> io::Result<Option<String>> {
        self.index.sent.as_deref().map(|n| self.read(n)).transpose()
    }

    /// Whether the server still has to hear about something.
    pub fn waiting(&self) -> bool {
        self.index.ours.is_some() || !self.index.copies.is_empty()
    }

    pub fn describe(&mut self, name: &str, role: Role) -> io::Result<()> {
        if self.index.name == name && self.index.role == role {
            return Ok(());
        }
        self.commit(Index { name: name.to_string(), role, ..self.index.clone() })
    }

    /// Keeps the document as it was at `seq`, unless something newer is kept
    /// already.
    pub fn draft(&mut self, seq: u64, json: &str) -> io::Result<()> {
        if seq <= self.seq {
            return Ok(());
        }
        let ours = Some(self.put(json)?);
        self.commit(Index { ours, ..self.index.clone() })?;
        self.seq = seq;
        Ok(())
    }

    /// Notes that `json` is about to be sent.
    pub fn sending(&mut self, json: &str) -> io::Result<()> {
        let same = self.ours()?.is_some_and(|ours| ours == json);
        let sent = if same { self.index.ours.clone() } else { Some(self.put(json)?) };
        self.commit(Index { sent, ..self.index.clone() })
    }

    /// The server has `base` now, which holds everything done up to `seq`.
    pub fn saved(&mut self, seq: u64, base: &Saved) -> io::Result<()> {
        let ours = if self.seq <= seq { None } else { self.index.ours.clone() };
        let name = self.put(&base.json)?;
        self.commit(Index { version: base.version, base: name, sent: None, ours, ..self.index.clone() })
    }

    /// The server's `base` was merged into the changes here, which gave
    /// `ours`. `copy` goes to the version history.
    pub fn merged(&mut self, seq: u64, base: &Saved, ours: Option<&str>, copy: Option<&str>) -> io::Result<()> {
        let mut index = self.index.clone();
        index.base = self.put(&base.json)?;
        index.version = base.version;
        index.sent = None;
        if let Some(copy) = copy {
            index.copies.push(self.put(copy)?);
        }
        if self.seq <= seq {
            index.ours = ours.map(|json| self.put(json)).transpose()?;
            self.seq = seq;
        }
        index.next = self.index.next;
        self.commit(index)
    }

    /// The next document for the version history.
    pub fn copy(&self) -> Option<io::Result<String>> {
        self.index.copies.first().map(|n| self.read(n))
    }

    pub fn copied(&mut self) -> io::Result<()> {
        let copies = self.index.copies.iter().skip(1).cloned().collect();
        self.commit(Index { copies, ..self.index.clone() })
    }
}

/// What is kept here for one account.
#[derive(Clone)]
pub struct Shelf(PathBuf);

/// Whether a file can be opened without a connection, and whether it has
/// changes that still have to be sent.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Here {
    pub kept: bool,
    pub waiting: bool,
}

impl Shelf {
    /// `root` belongs to one server.
    pub fn new(root: &Path, user: &User) -> Shelf {
        Shelf(root.join(safe(&user.id)))
    }

    pub fn file(&self, id: &str) -> PathBuf {
        self.0.join("files").join(safe(id))
    }

    pub fn list(&self) -> Vec<Meta> {
        fs::read(self.0.join(LIST)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn keep_list(&self, list: &[Meta]) {
        // Losing this only matters without a connection, and then the list
        // is just older.
        let _ = fs::create_dir_all(&self.0);
        let _ = serde_json::to_vec(list).map(|b| file::write(&self.0.join(LIST), &b));
    }

    /// The files kept here.
    pub fn ids(&self) -> Vec<String> {
        let Ok(dirs) = fs::read_dir(self.0.join("files")) else { return Vec::new() };
        dirs.flatten().filter_map(|d| d.file_name().into_string().ok()).collect()
    }

    pub fn here(&self, id: &str) -> Here {
        read_index(&self.file(id))
            .map_or(Here::default(), |i| Here { kept: true, waiting: i.ours.is_some() || !i.copies.is_empty() })
    }

    pub fn meta(&self, id: &str) -> Option<Meta> {
        let i = read_index(&self.file(id))?;
        let id = id.to_string();
        Some(Meta { id, name: i.name, updated_at: String::new(), current_version: i.version, role: i.role, owner_name: None })
    }

    fn picture(&self, key: &str) -> PathBuf {
        self.0.join("pictures").join(safe(key))
    }

    pub fn has_picture(&self, key: &str) -> bool {
        self.picture(key).exists()
    }

    pub fn read_picture(&self, key: &str) -> Option<Arc<[u8]>> {
        fs::read(self.picture(key)).ok().map(Arc::from)
    }

    pub fn keep_pictures(&self, pictures: &Assets) -> io::Result<()> {
        fs::create_dir_all(self.0.join("pictures"))?;
        for (key, bytes) in pictures {
            // Named by what is in them, so one that is there is the same.
            if !self.has_picture(key) {
                file::write(&self.picture(key), bytes)?;
            }
        }
        Ok(())
    }

    /// Whether a file is open somewhere, or on its way to the server.
    pub fn busy(&self) -> bool {
        self.ids().iter().any(|id| Entry::open(&self.file(id)).is_err_and(|e| e.kind() == io::ErrorKind::WouldBlock))
    }

    /// Removes what the server has as well. Answers how many files still
    /// have changes to send; those stay, with the pictures.
    pub fn clear(&self) -> usize {
        let mut left = 0;
        for id in self.ids() {
            // One that is in use may be about to change.
            let done = Entry::open(&self.file(&id)).is_ok_and(|e| e.is_none_or(|e| !e.waiting()));
            if done {
                let _ = fs::remove_dir_all(self.file(&id));
            } else {
                left += 1;
            }
        }
        if left == 0 {
            let _ = fs::remove_dir_all(&self.0);
        } else {
            let _ = fs::remove_file(self.0.join(LIST));
        }
        left
    }
}

/// Ids come from the server; as file names they stay inside their folder.
fn safe(id: &str) -> String {
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    id.chars().map(|c| if ok(c) { c } else { '_' }).collect()
}

/// Who was signed in last. The token itself is in the system's keychain.
pub fn account(root: &Path) -> Option<User> {
    serde_json::from_slice(&fs::read(root.join(ACCOUNT)).ok()?).ok()
}

pub fn remember_account(root: &Path, user: Option<&User>) -> io::Result<()> {
    let path = root.join(ACCOUNT);
    match user {
        Some(user) => {
            fs::create_dir_all(root)?;
            file::write(&path, &serde_json::to_vec(user)?)
        }
        None => match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ligma-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    fn saved(version: u64, json: &str) -> Saved {
        Saved { version, json: json.into() }
    }

    #[test]
    fn changes_outlive_the_app_and_never_go_back_in_time() {
        let d = temp("entry");
        let mut e = Entry::create(&d, "Poster", Role::Edit, &saved(3, "three")).unwrap();
        e.draft(2, "second").unwrap();
        e.draft(1, "first").unwrap();
        assert_eq!(Entry::open(&d).err().unwrap().kind(), io::ErrorKind::WouldBlock, "one window at a time");
        drop(e);

        let mut e = Entry::open(&d).unwrap().unwrap();
        assert_eq!((e.name(), e.role(), e.version()), ("Poster", Role::Edit, 3));
        assert_eq!((e.base().unwrap(), e.ours().unwrap().as_deref()), (saved(3, "three"), Some("second")));

        // Something was typed while the save was on its way.
        e.draft(5, "fifth").unwrap();
        e.sending("fifth").unwrap();
        e.draft(6, "sixth").unwrap();
        assert_eq!(e.sent().unwrap().as_deref(), Some("fifth"));
        e.saved(5, &saved(4, "fifth")).unwrap();
        assert_eq!((e.ours().unwrap().as_deref(), e.sent().unwrap()), (Some("sixth"), None));
        e.saved(6, &saved(5, "sixth")).unwrap();
        assert!(!e.waiting());
        assert_eq!(fs::read_dir(&d).unwrap().count(), 3, "the lock, the state and one version");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_merge_keeps_what_it_replaced_for_the_history() {
        let d = temp("merge");
        let mut e = Entry::create(&d, "Poster", Role::Edit, &saved(1, "one")).unwrap();
        e.draft(1, "mine").unwrap();
        e.merged(2, &saved(2, "theirs"), Some("both"), Some("mine")).unwrap();
        drop(e);
        let mut e = Entry::open(&d).unwrap().unwrap();
        assert_eq!((e.base().unwrap(), e.ours().unwrap().as_deref()), (saved(2, "theirs"), Some("both")));
        assert_eq!(e.copy().unwrap().unwrap(), "mine");
        e.saved(9, &saved(3, "both")).unwrap();
        assert!(e.waiting(), "the copy still has to go");
        e.copied().unwrap();
        assert!(!e.waiting() && e.copy().is_none());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn signing_out_keeps_only_unsent_work() {
        let root = temp("shelf");
        let user = User { id: "../u".into(), email: String::new(), name: String::new() };
        let shelf = Shelf::new(&root, &user);
        assert!(shelf.file("../../x").starts_with(&root) && !shelf.file("../../x").to_string_lossy().contains(".."));
        drop(Entry::create(&shelf.file("a"), "A", Role::Edit, &saved(1, "a")).unwrap());
        let mut b = Entry::create(&shelf.file("b"), "B", Role::Edit, &saved(1, "b")).unwrap();
        b.draft(1, "changed").unwrap();
        drop(b);
        shelf.keep_pictures(&vec![("p".into(), vec![1u8].into())]).unwrap();
        assert_eq!(shelf.here("b"), Here { kept: true, waiting: true });
        assert_eq!(shelf.clear(), 1);
        assert_eq!(shelf.ids(), ["b"]);
        assert!(shelf.has_picture("p"));
        fs::remove_dir_all(shelf.file("b")).unwrap();
        assert_eq!(shelf.clear(), 0);
        assert!(!shelf.has_picture("p"));
        fs::remove_dir_all(&root).unwrap();
    }
}
