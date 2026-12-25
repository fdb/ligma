//! Which font family a PDF's text is set in. The interpreter hands over
//! outlines, so names are matched up by the font file they come from.

use std::collections::HashMap;
use std::hash::Hash;

use hayro_interpret::font::{OutlineGlyph, StandardFont};
use hayro_interpret::hayro_syntax::object::dict::keys::*;
use hayro_interpret::hayro_syntax::object::{self, Array, Dict, Name, Object, Stream};
use hayro_interpret::hayro_syntax::Pdf;
use ligma_render::model::{BOLD, REGULAR};
use siphasher::sip128::{Hasher128, SipHasher13};

#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    /// Whether the app has this family.
    pub known: bool,
}

const STAND_INS: [StandardFont; 14] = [
    StandardFont::Helvetica,
    StandardFont::HelveticaBold,
    StandardFont::HelveticaOblique,
    StandardFont::HelveticaBoldOblique,
    StandardFont::Courier,
    StandardFont::CourierBold,
    StandardFont::CourierOblique,
    StandardFont::CourierBoldOblique,
    StandardFont::TimesRoman,
    StandardFont::TimesBold,
    StandardFont::TimesItalic,
    StandardFont::TimesBoldItalic,
    StandardFont::ZapfDingBats,
    StandardFont::Symbol,
];

/// What a PDF says about a font.
#[derive(Clone, Default, PartialEq)]
struct Label {
    /// The PostScript name.
    name: String,
    /// The family as its designers spell it, where the file has it.
    family: String,
    weight: Option<u16>,
}

pub struct Fonts {
    /// Labels by the hash of the embedded file.
    labels: HashMap<u128, Label>,
    /// Fonts the file only names.
    absent: Vec<Label>,
    /// Families the app has, by their name without spaces.
    families: HashMap<String, String>,
    faces: HashMap<u128, Face>,
    /// The names of the fonts that take the place of absent ones.
    stand_ins: HashMap<u128, &'static str>,
}

impl Fonts {
    pub fn new(pdf: &Pdf, families: &[String]) -> Fonts {
        let mut fonts = Fonts {
            labels: HashMap::new(),
            absent: Vec::new(),
            families: families.iter().map(|f| (squash(f), f.clone())).collect(),
            faces: HashMap::new(),
            stand_ins: STAND_INS.iter().map(|f| (file_key(f.get_font_data().0.as_ref().as_ref()), f.postscript_name())).collect(),
        };
        for object in pdf.objects() {
            let dict = match &object {
                Object::Dict(d) => d,
                Object::Stream(s) => s.dict(),
                _ => continue,
            };
            fonts.register(dict);
            // Fonts can also be written out where they are used. The others
            // are objects of their own.
            let resources = dict.get::<Dict>(RESOURCES);
            for list in [Some(dict), resources.as_ref()].into_iter().flatten().filter_map(|d| d.get::<Dict>(FONT)) {
                let inline = list.keys().filter(|name| list.get_ref(name).is_none());
                for font in inline.filter_map(|name| list.get::<Dict>(name)) {
                    fonts.register(&font);
                }
            }
        }
        fonts
    }

    /// Notes the name of a font, if that's what `dict` describes.
    fn register(&mut self, dict: &Dict) {
        if dict.get::<Name>(TYPE).is_none_or(|t| t.as_ref() != FONT) {
            return;
        }
        let Some(name) = dict.get::<Name>(BASE_FONT) else { return };
        let name = String::from_utf8_lossy(name.as_ref()).into_owned();
        // A composite font keeps its file with its only descendant.
        let inner = dict.get::<Array>(DESCENDANT_FONTS).and_then(|a| a.iter::<Dict>().next());
        let descriptor = inner.as_ref().unwrap_or(dict).get::<Dict>(FONT_DESC);
        let label = Label {
            name,
            family: descriptor
                .as_ref()
                .and_then(|d| d.get::<object::String>(FONT_FAMILY))
                .map(|s| super::pdf_text(s.as_bytes()).trim().to_string())
                .unwrap_or_default(),
            weight: descriptor
                .as_ref()
                .and_then(|d| d.get::<f32>(FONT_WEIGHT))
                .map(|w| w as u16)
                .filter(|w| (1..=1000).contains(w)),
        };
        let file = descriptor.and_then(|d| {
            [FONT_FILE, FONT_FILE2, FONT_FILE3].into_iter().find_map(|key| d.get::<Stream>(key))
        });
        match file.and_then(|f| f.decoded().ok()) {
            Some(bytes) => {
                self.labels.insert(file_key(&bytes), label);
            }
            None if self.absent.contains(&label) => {}
            None => self.absent.push(label),
        }
    }

    pub fn face(&mut self, glyph: &OutlineGlyph) -> Face {
        let key = glyph.identifier().font_key();
        if let Some(face) = self.faces.get(&key) {
            return face.clone();
        }
        let data = glyph.font_data();
        let named = |name: String| Label { name, ..Label::default() };
        let label = self
            .labels
            .get(&key)
            .cloned()
            .or_else(|| data.as_ref().and_then(|d| d.postscript_name.clone()).map(named))
            .or_else(|| self.original(self.stand_ins.get(&key).copied().unwrap_or_default()))
            .unwrap_or_else(|| named("Helvetica".to_string()));
        let mut face = self.read(&label);
        if let Some(d) = data {
            face.italic |= d.is_italic;
            // Subsets often say regular whatever they are.
            if let Some(w) = d.weight.map(|w| w as u16).filter(|w| face.weight == REGULAR && (100..=1000).contains(w)) {
                face.weight = w;
            }
        }
        self.faces.insert(key, face.clone());
        face
    }

    /// Which of the fonts the file only names `stand_in` is most likely for.
    fn original(&self, stand_in: &str) -> Option<Label> {
        if let [only] = self.absent.as_slice() {
            return Some(only.clone());
        }
        let stand_in = Label { name: stand_in.to_string(), ..Label::default() };
        let look = self.read(&stand_in);
        let alike = |label: &&Label| {
            let face = self.read(label);
            (face.weight >= 600) == (look.weight >= 600) && face.italic == look.italic
        };
        let same_kind = |label: &&Label| {
            let name = squash(&label.name);
            match look.family.as_str() {
                "Helvetica" => name.contains("arial") || name.contains("helvetica"),
                family => name.contains(&squash(family)),
            }
        };
        let mut others = self.absent.iter().filter(alike).filter(|l| {
            !["arial", "helvetica", "times", "courier", "symbol"].iter().any(|k| squash(&l.name).contains(k))
        });
        let certain = self.absent.iter().filter(alike).find(same_kind).or_else(|| others.next().filter(|_| others.next().is_none()));
        certain.cloned().or(Some(stand_in).filter(|l| !l.name.is_empty()))
    }

    /// Splits a PostScript name such as `ABCDEF+SourceSerif4-BoldItalic`.
    fn read(&self, label: &Label) -> Face {
        let name = label.name.as_str();
        let name = match name.split_once('+') {
            Some((tag, rest)) if tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()) => rest,
            _ => name,
        };
        let (base, style) = name.split_once(['-', ',']).unwrap_or((name, ""));
        let mut words = split_words(base);
        let mut styles = split_words(style);
        let ending = |w: &str| matches!(w, "MT" | "PS" | "PSMT" | "Regular" | "Roman" | "Book" | "Bd" | "It");
        while words.len() > 1 && words != ["Times", "New", "Roman"] && words.last().is_some_and(|w| ending(w) || is_style(w)) {
            // `Arial Black` and the like are families of their own.
            if self.families.contains_key(&squash(&words.join(""))) {
                break;
            }
            styles.extend(words.pop());
        }
        let style = styles.concat().to_lowercase();
        let has = |all: &[&str]| all.iter().any(|w| style.contains(w));
        let weight = WEIGHTS.iter().find(|(w, _)| style.contains(w)).map(|(_, w)| *w);
        let family = words.join(" ");
        let known = self.families.get(&squash(&family)).or_else(|| self.families.get(&squash(&label.family))).cloned();
        let family = if label.family.is_empty() { respell(family) } else { label.family.clone() };
        Face {
            weight: weight.or(label.weight).unwrap_or(REGULAR),
            italic: has(&["italic", "oblique", "slanted"]) || styles.iter().any(|w| w == "It"),
            known: known.is_some(),
            family: known.unwrap_or(family).chars().filter(|c| !c.is_control() && !"<>\"';".contains(*c)).take(64).collect(),
        }
    }
}

/// What style names say about weight. The first that fits counts.
const WEIGHTS: [(&str, u16); 21] = [
    ("extralight", 200),
    ("ultralight", 200),
    ("extrabold", 800),
    ("ultrabold", 800),
    ("extrablack", 950),
    ("semibold", 600),
    ("semibd", 600),
    ("demibold", 600),
    ("demi", 600),
    ("semilight", 350),
    ("hairline", 100),
    ("thin", 100),
    ("light", 300),
    ("medium", 500),
    ("black", 900),
    ("blk", 900),
    ("heavy", 900),
    ("hvy", 900),
    ("bold", BOLD),
    ("bd", BOLD),
    ("book", REGULAR),
];

/// Family names with capitals or digits inside a word.
fn respell(family: String) -> String {
    [("Deja Vu", "DejaVu"), ("Jet Brains", "JetBrains"), ("Open Dyslexic", "OpenDyslexic"), ("CJ Kjp", "CJK JP"), ("CJKJP", "CJK JP")]
        .iter()
        .fold(family, |f, (split, whole)| f.replace(split, whole))
}

fn is_style(word: &str) -> bool {
    let w = word.to_lowercase();
    ["bold", "italic", "oblique", "light", "medium", "black", "heavy", "thin", "semibold", "regular"].contains(&w.as_str())
}

/// The name in small letters without spaces, to compare spellings.
fn squash(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// `IBMPlexMono` as `IBM`, `Plex`, `Mono`.
fn split_words(name: &str) -> Vec<String> {
    let chars: Vec<char> = name.chars().collect();
    let mut words: Vec<String> = vec![String::new()];
    for (i, &c) in chars.iter().enumerate() {
        let after = i.checked_sub(1).map(|i| chars[i]);
        let before = chars.get(i + 1);
        let starts = match after {
            None => false,
            Some(a) if c.is_uppercase() => {
                !a.is_uppercase() || before.is_some_and(|b| b.is_lowercase())
            }
            // Not in `CMR10`, which is one name.
            Some(a) => c.is_ascii_digit() && a.is_lowercase(),
        };
        if matches!(c, ' ' | '_' | '-') {
            words.push(String::new());
        } else {
            if starts {
                words.push(String::new());
            }
            if let Some(w) = words.last_mut() {
                w.push(c);
            }
        }
    }
    words.retain(|w| !w.is_empty());
    words
}

/// The key hayro gives a font file. It has no way to ask for a font's name.
fn file_key(bytes: &[u8]) -> u128 {
    let mut state = SipHasher13::new();
    (bytes, 0u32).hash(&mut state);
    state.finish128().as_u128()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postscript_names_become_families() {
        let families = ["Source Serif 4", "DM Sans", "Arial Black", "Arial"].map(|f| (squash(f), f.to_string()));
        let fonts = Fonts { labels: HashMap::new(), absent: vec![], families: families.into(), faces: HashMap::new(), stand_ins: HashMap::new() };
        let read = |name: &str| {
            let f = fonts.read(&Label { name: name.to_string(), ..Label::default() });
            (f.family, f.weight, f.italic, f.known)
        };
        let is = |family: &str, weight, italic, known| (family.to_string(), weight, italic, known);
        assert_eq!(read("ABCDEF+SourceSerif4-BoldItalic"), is("Source Serif 4", 700, true, true));
        assert_eq!(read("DMSans-Regular"), is("DM Sans", 400, false, true));
        assert_eq!(read("ArialMT"), is("Arial", 400, false, true));
        assert_eq!(read("Arial,Bold"), is("Arial", 700, false, true));
        assert_eq!(read("ArialBlack"), is("Arial Black", 400, false, true));
        assert_eq!(read("TimesNewRomanPS-BoldMT"), is("Times New Roman", 700, false, false));
        assert_eq!(read("IBMPlexMono-It"), is("IBM Plex Mono", 400, true, false));
        assert_eq!(read("Inter-ExtraBoldItalic"), is("Inter", 800, true, false));
        assert_eq!(read("CMR10"), is("CMR10", 400, false, false));
        assert_eq!(read("Times-Roman"), is("Times", 400, false, false));
        assert_eq!(read(""), is("", 400, false, false));
    }
}
