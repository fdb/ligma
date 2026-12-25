//! The fonts installed on this computer.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use fontdb::{Database, Family, ID, Query, Source, Stretch, Style, Weight};
use ligma_render::typeset::{DEFAULT_FAMILY, FontBytes, FontData, FontSource, covers};

/// Tried first for characters the chosen family lacks, before every other
/// installed font.
const FALLBACKS: &[&str] = &[
    "PingFang SC", "Hiragino Sans", "Apple SD Gothic Neo", "Geeza Pro", "Arial Hebrew", "Kohinoor Devanagari",
    "Thonburi", "Apple Symbols", "Zapf Dingbats", "STIX Two Math", "Arial Unicode MS", // macOS
    "Segoe UI", "Microsoft YaHei", "Yu Gothic", "Malgun Gothic", "Nirmala UI", "Segoe UI Symbol", // Windows
    "Noto Sans", "Noto Sans CJK SC", "Noto Sans Arabic", "Noto Sans Hebrew", "Noto Sans Symbols2", "DejaVu Sans",
];

pub struct SystemFonts {
    db: Arc<Database>,
    files: HashMap<PathBuf, FontBytes>,
}

impl SystemFonts {
    pub fn new(db: Arc<Database>) -> Self {
        SystemFonts { db, files: HashMap::new() }
    }

    fn find(&self, family: &str, bold: bool, italic: bool) -> Option<ID> {
        let query = |style| {
            self.db.query(&Query {
                families: &[Family::Name(family)],
                weight: if bold { Weight::BOLD } else { Weight::NORMAL },
                stretch: Stretch::Normal,
                style,
            })
        };
        if italic { query(Style::Italic).or_else(|| query(Style::Normal)) } else { query(Style::Normal) }
    }

    fn data(&mut self, id: ID) -> Option<FontData> {
        let (source, index) = self.db.face_source(id)?;
        let bytes: FontBytes = match source {
            Source::Binary(b) | Source::SharedFile(_, b) => b,
            Source::File(path) => match self.files.get(&path) {
                Some(b) => b.clone(),
                None => {
                    let b: FontBytes = Arc::new(std::fs::read(&path).ok()?);
                    self.files.insert(path, b.clone());
                    b
                }
            },
        };
        let italic = self.db.face(id).is_some_and(|f| f.style != Style::Normal);
        Some(FontData { bytes, index, italic })
    }
}

impl FontSource for SystemFonts {
    fn load(&mut self, family: &str, bold: bool, italic: bool) -> Option<FontData> {
        if family.eq_ignore_ascii_case(DEFAULT_FAMILY) {
            return None; // the bundled copy, so documents look the same everywhere
        }
        let id = self.find(family, bold, italic)?;
        self.data(id)
    }

    fn fallback(&mut self, c: char, bold: bool, italic: bool) -> Option<FontData> {
        let mut seen = BTreeSet::new();
        let mut ids: Vec<ID> = FALLBACKS.iter().filter_map(|f| self.find(f, bold, italic)).collect();
        ids.extend(
            self.db
                .faces()
                .filter(|f| f.style == Style::Normal && f.weight == Weight::NORMAL)
                .filter(|f| f.families.first().is_some_and(|(name, _)| seen.insert(name.clone())))
                .map(|f| f.id),
        );
        ids.into_iter().find_map(|id| {
            let known = self.files.len();
            let data = self.data(id)?;
            if covers(&data, c) {
                return Some(data);
            }
            // Don't hold on to every font that was only looked at.
            if self.files.len() > known
                && let Some((Source::File(path), _)) = self.db.face_source(id)
            {
                self.files.remove(&path);
            }
            None
        })
    }
}

/// Reads every installed font's name. Slow enough to belong off the UI thread.
pub fn scan() -> (Arc<Database>, Vec<String>) {
    let mut db = Database::new();
    db.load_system_fonts();
    let mut names: BTreeSet<String> = db
        .faces()
        .filter_map(|f| f.families.first().map(|(name, _)| name.clone()))
        .filter(|name| !name.starts_with('.')) // the system's private faces
        .collect();
    names.insert(DEFAULT_FAMILY.to_string());
    (Arc::new(db), names.into_iter().collect())
}
