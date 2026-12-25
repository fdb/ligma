//! `.ligma` files: the document as the web app stores it, plus the pictures
//! it uses, in one JSON file.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::Deserialize;

pub type Assets = Vec<(String, Arc<[u8]>)>;

#[derive(Deserialize)]
struct Extras {
    #[serde(default)]
    assets: BTreeMap<String, String>,
    /// Crash backups only: the file the document came from.
    #[serde(default)]
    original: Option<PathBuf>,
}

pub struct Loaded {
    pub json: String,
    pub assets: Assets,
    pub original: Option<PathBuf>,
}

/// Adds a picture of the whole document to its file. It goes last, because
/// the Quick Look extensions in `mac/quicklook` only read the end.
pub fn with_preview(mut file: String, preview: &[u8]) -> String {
    file.truncate(file.trim_end().strip_suffix('}').map_or(file.len(), str::len));
    file.push_str(",\"preview\":\"");
    BASE64.encode_string(preview, &mut file);
    file.push_str("\"}");
    file
}

/// Adds the pictures to a document. `original` is set in crash backups.
pub fn encode(doc: &str, assets: &Assets, original: Option<&Path>) -> String {
    let mut out = doc.trim_end().strip_suffix('}').unwrap_or(doc).to_string();
    out.push_str(",\"assets\":{");
    for (i, (key, bytes)) in assets.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(key);
        out.push_str("\":\"");
        BASE64.encode_string(bytes, &mut out);
        out.push('"');
    }
    out.push('}');
    if let Some(path) = original.and_then(|p| serde_json::to_string(p).ok()) {
        out.push_str(",\"original\":");
        out.push_str(&path);
    }
    out.push('}');
    out
}

pub fn read(path: &Path) -> Result<Loaded, String> {
    let json = std::fs::read_to_string(path).map_err(|e| format!("“{}” can't be opened: {e}.", name(path)))?;
    decode(json).ok_or_else(|| format!("“{}” isn't a Ligma file, or it is damaged.", name(path)))
}

pub fn decode(json: String) -> Option<Loaded> {
    let extras: Extras = serde_json::from_str(&json).ok()?;
    let mut assets = Vec::new();
    for (key, data) in extras.assets {
        assets.push((key, BASE64.decode(data).ok()?.into()));
    }
    Some(Loaded { json, assets, original: extras.original })
}

/// Replaces a file in one step: whatever goes wrong, the disk holds either
/// the old contents or the new ones.
pub fn write(path: &Path, contents: &[u8]) -> io::Result<()> {
    // A link keeps pointing at the file it names.
    let path = &path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mut temp = path.as_os_str().to_owned();
    temp.push(format!(".{}.tmp", std::process::id()));
    let temp = PathBuf::from(temp);
    let written = (|| {
        let mut f = File::create(&temp)?;
        f.write_all(contents)?;
        if let Ok(old) = std::fs::metadata(path) {
            f.set_permissions(old.permissions())?;
        }
        f.sync_all()?;
        std::fs::rename(&temp, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// A path's file name without its extension, as the window title shows it.
pub fn name(path: &Path) -> String {
    path.file_stem().map_or_else(|| "Untitled".to_string(), |n| n.to_string_lossy().into_owned())
}

/// The documents opened or saved last, newest first, without those that are
/// gone.
pub fn recent(dir: &Path) -> Vec<PathBuf> {
    let list: Vec<PathBuf> =
        std::fs::read(dir.join(RECENT)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    list.into_iter().filter(|p| p.exists()).collect()
}

/// Moves a document to the top of the recent ones.
pub fn remember(dir: &Path, path: &Path) {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut list = recent(dir);
    list.retain(|p| *p != path);
    list.insert(0, path);
    list.truncate(10);
    // Losing this list is not worth interrupting anyone for.
    if let Ok(json) = serde_json::to_vec(&list) {
        let _ = std::fs::create_dir_all(dir);
        let _ = write(&dir.join(RECENT), &json);
    }
}

pub fn forget_recent(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(RECENT));
}

const RECENT: &str = "Recent.json";

/// This session's crash backup. A lock held for as long as the app runs tells
/// a later launch which backups belong to a session that never ended.
pub struct Backup {
    path: PathBuf,
    lock: PathBuf,
    _held: File,
}

impl Backup {
    pub fn new(dir: &Path) -> io::Result<Backup> {
        std::fs::create_dir_all(dir)?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let base = format!("{stamp}-{}", std::process::id());
        let lock = dir.join(format!("{base}.lock"));
        let held = OpenOptions::new().create_new(true).write(true).open(&lock)?;
        held.try_lock().map_err(io::Error::from)?;
        Ok(Backup { path: dir.join(format!("{base}.ligma")), lock, _held: held })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn clear(&self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Drop for Backup {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.lock);
    }
}

/// The backups left by sessions that crashed, newest first. Lock files of
/// sessions that left nothing behind are cleaned up on the way.
pub fn orphans(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "ligma") {
            if path.extension().is_some_and(|e| e == "lock") && !path.with_extension("ligma").exists() && free(&path) {
                let _ = std::fs::remove_file(&path);
            }
            continue;
        }
        let lock = path.with_extension("lock");
        if !lock.exists() || free(&lock) {
            found.push(path);
        }
    }
    found.sort_by(|a, b| b.cmp(a));
    found
}

fn free(lock: &Path) -> bool {
    File::open(lock).is_ok_and(|f| f.try_lock().is_ok())
}

/// Removes a backup and its lock once the document is safe elsewhere.
pub fn forget(backup: &Path) {
    let _ = std::fs::remove_file(backup);
    let _ = std::fs::remove_file(backup.with_extension("lock"));
}

/// Where backups live.
pub fn data_dir() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(target_os = "macos") {
        var("HOME")?.join("Library/Application Support")
    } else if cfg!(windows) {
        var("LOCALAPPDATA")?
    } else {
        var("XDG_DATA_HOME").or_else(|| Some(var("HOME")?.join(".local/share")))?
    };
    Some(base.join("Ligma"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ligma-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn pictures_and_origin_survive_a_round_trip() {
        let assets: Assets = vec![("ab".into(), vec![0u8, 1, 255].into()), ("cd".into(), vec![].into())];
        let text = encode(r#"{"version":2,"nodes":[],"next_id":1}"#, &assets, Some(Path::new("/tmp/a \"b\".ligma")));
        let back = decode(text).unwrap();
        assert_eq!(back.assets, assets);
        assert_eq!(back.original.unwrap(), Path::new("/tmp/a \"b\".ligma"));
        assert!(ligma_editor::Engine::new().load_json(&back.json));
    }

    #[test]
    fn a_preview_is_the_last_thing_in_a_file() {
        let assets: Assets = vec![("ab".into(), vec![1u8, 2].into())];
        let doc = r#"{"version":2,"nodes":[],"next_id":1}"#;
        let text = with_preview(encode(doc, &assets, None), b"picture");
        assert!(text.ends_with(r#","preview":"cGljdHVyZQ=="}"#), "{text}");
        let back = decode(text).unwrap();
        assert_eq!(back.assets, assets);
        assert!(ligma_editor::Engine::new().load_json(&back.json));
    }

    #[test]
    fn a_failed_save_leaves_the_old_file_alone() {
        let d = dir("save");
        let path = d.join("doc.ligma");
        write(&path, b"one").unwrap();
        write(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1, "no temporary file stays behind");
        assert!(write(&d.join("missing/doc.ligma"), b"x").is_err());
        // A directory in the way makes the final rename fail.
        let blocked = d.join("folder.ligma");
        std::fs::create_dir(&blocked).unwrap();
        std::fs::write(blocked.join("x"), b"").unwrap();
        assert!(write(&blocked, b"x").is_err());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn only_backups_of_ended_sessions_are_offered() {
        let d = dir("backup");
        let live = Backup::new(&d).unwrap();
        std::fs::write(live.path(), b"{}").unwrap();
        assert!(orphans(&d).is_empty(), "this session still runs");
        let path = live.path().to_path_buf();
        drop(live); // a crash also leaves the lock file, but no longer locked
        std::fs::write(path.with_extension("lock"), b"").unwrap();
        assert_eq!(orphans(&d), [path.clone()]);
        forget(&path);
        assert!(orphans(&d).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn damaged_files_are_refused() {
        assert!(decode("{\"version\":2".into()).is_none());
        assert!(decode("{\"assets\":{\"a\":\"***\"}}".into()).is_none());
    }
}
