//! Copying and pasting through the system clipboard, so that layers travel
//! between documents and windows, and pictures and text come in from other
//! apps.

use ligma_render::ExportFormat;
use rune::clipboard::MAX_FORMAT_BYTES;
use rune::{ClipboardContent, ClipboardOffer, Tx};

use crate::app::{PLACED_SIZE, State, place_files, report};
use crate::file;

/// What layers are called on the clipboard.
const LAYERS: &str = "application/x-ligma";

/// Copies the selection.
pub fn copy(s: &mut State, tx: &mut Tx) {
    s.engine.copy_selection();
    let assets = s.cache.borrow().images.used(&s.engine.clipboard_image_keys());
    let layers = file::encode(&s.engine.clipboard_json(), &assets, None);
    tx.copy_formats(ClipboardOffer::new().mime(LAYERS, layers.clone()));
    s.copied = Some(layers);
}

/// Copies one layer as a picture for other apps, with enough pixels for a
/// sharp screen.
pub fn copy_png(s: &mut State, id: u32, tx: &mut Tx) {
    let png = s.exported(id, 2.0, ExportFormat::Png).and_then(|png| match png.len() {
        0..=MAX_FORMAT_BYTES => Ok(png),
        _ => Err("This layer is too large to copy as a picture. Export it instead.".into()),
    });
    if let Some(png) = report(s, png) {
        tx.copy_formats(ClipboardOffer::new().mime("image/png", png));
        s.notice = Some("Copied as PNG.".into());
    }
}

/// Pastes layers, or else whatever picture, file or text the clipboard has.
/// Layers can go exactly where they were copied from.
pub fn paste(in_place: bool, tx: &mut Tx) {
    tx.read_clipboard_format(LAYERS, move |s: &mut State, layers, tx| {
        let layers = layers.and_then(|b| String::from_utf8(b).ok());
        match layers {
            Some(layers) => {
                paste_layers(s, layers, in_place);
                s.reveal_selection();
            }
            None => tx.read_clipboard(|s: &mut State, content, _| {
                paste_content(s, content);
                s.reveal_selection();
            }),
        }
    });
}

fn paste_layers(s: &mut State, layers: String, in_place: bool) {
    // The engine moves its copy along with every paste, so that copies don't
    // cover each other. Only something new replaces it.
    if s.copied.as_ref() != Some(&layers) || s.engine.clipboard_len() == 0 {
        let Some(doc) = file::decode(layers.clone()) else { return };
        if !s.engine.set_clipboard_json(&doc.json) {
            return;
        }
        for (key, bytes) in doc.assets {
            s.cache.borrow_mut().images.insert(key, bytes);
        }
        s.copied = Some(layers);
    }
    let (vw, vh) = s.view();
    if in_place {
        s.engine.paste_in_place();
    } else {
        s.engine.paste_in_view(vw, vh);
    }
}

/// Whether text is an SVG file, or an `<svg>` element copied from a page.
fn is_svg(text: &str) -> bool {
    let text = text.trim_start_matches('\u{feff}').trim_start();
    text.starts_with("<svg") || ["<?xml", "<!--", "<!DOCTYPE svg"].iter().any(|s| text.starts_with(s)) && text.contains("<svg")
}

fn paste_content(s: &mut State, content: &ClipboardContent) {
    if !content.files().is_empty() {
        place_files(s, content.files(), None);
    } else if is_svg(content.text()) && s.import_svg(content.text(), "Pasted SVG", None).is_ok() {
        // Markup that can't be imported is pasted as the text it is.
    } else if let Some(image) = content.image() {
        let placed = s.place_image(image.png().to_vec(), None, PLACED_SIZE);
        report(s, placed);
    } else if !content.text().trim().is_empty() {
        let text = content.text().trim_end().replace("\r\n", "\n");
        let (vw, vh) = s.view();
        let (x, y) = s.to_world(vw / 2.0, vh / 2.0);
        let h = 22.0 * text.lines().count() as f64;
        s.engine.add_text(&text, x - 160.0, y - h / 2.0, 480.0, h);
    }
}
