//! What goes over the network for one cloud file. This runs on threads of
//! its own and never touches the open document: it reads and writes what
//! `store` keeps, and answers with what the window has to do.

use std::collections::{BTreeSet, HashSet};
use std::io;
use std::sync::{Mutex, MutexGuard};

use ligma_editor::{Engine, Update};

use super::api::{Client, Fail, Put, Saved};
use super::store::{Entry, Shelf};

/// A cloud file in use, shared by the window and the threads that sync it.
/// Its files are free for others once the last of them lets go.
pub struct Doc {
    pub id: String,
    pub shelf: Shelf,
    entry: Mutex<Entry>,
    /// Held while talking to the server, so that saves and merges of the
    /// same file wait for each other.
    net: Mutex<()>,
    /// Pictures the server got from here.
    uploaded: Mutex<HashSet<String>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    Net(Fail),
    /// This computer can't store the file.
    Disk(String),
}

impl From<Fail> for Trouble {
    fn from(f: Fail) -> Self {
        Trouble::Net(f)
    }
}

impl From<io::Error> for Trouble {
    fn from(e: io::Error) -> Self {
        Trouble::Disk(e.to_string())
    }
}

/// A newer version from the server, and the version that the changes here
/// started from.
pub struct Theirs {
    pub base: Saved,
    pub theirs: Saved,
}

pub enum Sent {
    Saved(u64),
    /// Someone else was first: merge this, and send again.
    Merge(Theirs),
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A thread that panicked left the disk in a state it can be read from.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The pictures a document uses.
pub fn pictures(json: &str) -> BTreeSet<String> {
    let mut e = Engine::new();
    if e.load_json(json) { e.image_keys() } else { BTreeSet::new() }
}

impl Doc {
    pub fn new(id: &str, shelf: Shelf, entry: Entry) -> Doc {
        Doc { id: id.to_string(), shelf, entry: Mutex::new(entry), net: Mutex::default(), uploaded: Mutex::default() }
    }

    pub fn entry(&self) -> MutexGuard<'_, Entry> {
        lock(&self.entry)
    }

    /// Saves the document as it was at `seq`.
    pub fn send(&self, client: &Client, seq: u64, json: &str) -> Result<Sent, Trouble> {
        let _net = lock(&self.net);
        self.send_now(client, seq, json)
    }

    fn send_now(&self, client: &Client, seq: u64, json: &str) -> Result<Sent, Trouble> {
        let (base, unsure) = {
            let entry = self.entry();
            (entry.base()?, entry.sent()?.is_some())
        };
        // An earlier save may have arrived even though its answer didn't.
        if unsure && let Some(theirs) = self.newer(client)? {
            return Ok(Sent::Merge(theirs));
        }
        self.send_pictures(client, &base.json, json)?;
        // An answer can get lost on the way back. Then this tells our own
        // changes from someone else's.
        self.entry().sending(json)?;
        match client.save(&self.id, json, base.version)? {
            Put::Saved(version) => {
                self.entry().saved(seq, &Saved { version, json: json.to_string() })?;
                self.send_copies(client)?;
                Ok(Sent::Saved(version))
            }
            Put::Stale => match self.newer(client)? {
                Some(theirs) => Ok(Sent::Merge(theirs)),
                None => Err(Fail::Offline.into()),
            },
        }
    }

    fn send_pictures(&self, client: &Client, base: &str, json: &str) -> Result<(), Trouble> {
        let known = pictures(base);
        for key in pictures(json) {
            if known.contains(&key) || lock(&self.uploaded).contains(&key) {
                continue;
            }
            // One that isn't here can't be sent; the server may well have it.
            let Some(bytes) = self.shelf.read_picture(&key) else { continue };
            client.add_picture(&bytes)?;
            lock(&self.uploaded).insert(key);
        }
        Ok(())
    }

    /// Sends what still has to go to the version history.
    pub fn send_copies(&self, client: &Client) -> Result<(), Trouble> {
        loop {
            let Some(copy) = self.entry().copy() else { return Ok(()) };
            client.keep_copy(&self.id, &copy?)?;
            self.entry().copied()?;
        }
    }

    /// Asks for the server's version, if there is one that isn't here yet.
    pub fn fetch(&self, client: &Client) -> Result<Option<Theirs>, Trouble> {
        let _net = lock(&self.net);
        self.newer(client)
    }

    fn newer(&self, client: &Client) -> Result<Option<Theirs>, Trouble> {
        let theirs = client.load(&self.id)?;
        let (mut base, sent) = {
            let entry = self.entry();
            (entry.base()?, entry.sent()?)
        };
        if theirs.version <= base.version {
            return Ok(None);
        }
        if let Some(sent) = sent {
            // Did our last save arrive after all? Then that is the base.
            let next = base.version + 1;
            let arrived = if theirs.version == next {
                theirs.json == sent
            } else {
                match client.load_version(&self.id, next) {
                    Ok(json) => json == sent,
                    Err(Fail::Refused(_)) => false,
                    Err(e) => return Err(e.into()),
                }
            };
            if arrived {
                base = Saved { version: next, json: sent };
            }
        }
        Ok(Some(Theirs { base, theirs }))
    }

    /// Sends the changes of a file that no window has open. When merging
    /// gives conflicts, everything stays as it is until someone opens the
    /// file, because only then can the conflicts be shown.
    pub fn push(&self, client: &Client) -> Result<(), Trouble> {
        let _net = lock(&self.net);
        for _ in 0..5 {
            let Some(ours) = self.entry().ours()? else { break };
            let Sent::Merge(Theirs { base, theirs }) = self.send_now(client, u64::MAX, &ours)? else { return Ok(()) };
            let mut e = Engine::new();
            if !e.load_json(&ours) {
                return Ok(());
            }
            let merged = match e.update(&base.json, &theirs.json) {
                Update::Same => None,
                Update::Ahead => Some(e.to_json()),
                Update::Busy | Update::Unreadable => return Ok(()),
            };
            if e.conflict_count() > 0 {
                return Ok(());
            }
            let copy = (base != theirs).then_some(ours.as_str());
            self.entry().merged(u64::MAX, &theirs, merged.as_deref(), copy)?;
        }
        self.send_copies(client)
    }
}
