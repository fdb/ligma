//! Writes PDFs and reads them back the way a viewer would.

use std::sync::Arc;

use hayro_interpret::font::GlyphRun;
use hayro_interpret::hayro_cmap::BfString;
use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::kurbo::BezPath;
use hayro_interpret::*;
use ligma_formats::orientation::with_orientation;
use ligma_formats::pdf_export::{export_pdf, PdfExport, Resources};
use ligma_render::tree::{artboards, shift_subtree};
use ligma_render::typeset::{BundledFonts, Typesetter};
use ligma_render::{Node, NodeKind, Paint};

fn node(id: u32, kind: NodeKind, [x, y, w, h]: [f64; 4]) -> Node {
    let fills = vec![ligma_render::Paint::solid("#336699", 1.0)];
    Node { x, y, w, h, fills, ..Node::new(id, format!("Layer {id}"), kind) }
}

fn text(id: u32, at: [f64; 4], text: &str) -> Node {
    Node { text: text.into(), ..node(id, NodeKind::Text, at) }
}

fn export_with(root: &[Node], pages: &[u32], image: &dyn Fn(&str) -> Option<Arc<[u8]>>) -> PdfExport {
    let mut type_ = Typesetter::new(Box::new(BundledFonts));
    export_pdf(root, pages, "Test", Resources { type_: &mut type_, image }).unwrap()
}

fn export(root: &[Node], pages: &[u32]) -> PdfExport {
    export_with(root, pages, &|_| None)
}

/// What a page shows.
#[derive(Default)]
struct Seen {
    text: String,
    paths: usize,
    /// Where the pictures' corners land: top left, then top right.
    pictures: Vec<[(i32, i32); 2]>,
}

impl<'a> Device<'a> for Seen {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {
        self.paths += 1;
    }
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, _: DrawProps<'a>, _: &DrawMode) {
        for g in run.glyphs() {
            match g.as_unicode() {
                Some(BfString::Char(c)) => self.text.push(c),
                Some(BfString::String(s)) => self.text.push_str(&s),
                None => self.text.push('?'),
            }
        }
    }
    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        let at = |x: f64, y: f64| {
            let p = props.transform * kurbo::Point::new(x, y);
            (p.x.round() as i32, p.y.round() as i32)
        };
        self.pictures.push([at(0.0, 0.0), at(f64::from(image.width()), 0.0)]);
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// Each page's size and content.
fn read(pdf: &[u8]) -> Vec<((f32, f32), Seen)> {
    let pdf = Pdf::new(pdf.to_vec()).unwrap();
    pdf.pages()
        .iter()
        .map(|page| {
            let (w, h) = page.render_dimensions();
            let cache = InterpreterCache::new();
            let bbox = kurbo::Rect::new(0.0, 0.0, f64::from(w), f64::from(h));
            let to_page = page.initial_transform(true).to_kurbo();
            let mut ctx = Context::new(to_page, bbox, &cache, page.xref(), InterpreterSettings::default());
            let mut seen = Seen::default();
            interpret_page(page, &mut ctx, &mut seen);
            ((w, h), seen)
        })
        .collect()
}

#[test]
fn text_stays_text_and_shapes_stay_shapes() {
    let mut frame = node(1, NodeKind::Frame, [0.0, 0.0, 400.0, 300.0]);
    frame.children = vec![
        node(2, NodeKind::Ellipse, [10.0, 10.0, 50.0, 50.0]),
        text(3, [10.0, 100.0, 380.0, 40.0], "Office waffles, naïve"),
    ];
    let out = export(&[frame], &[1]);
    assert!(out.skipped.is_empty());
    let pages = read(&out.bytes);
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].0, (400.0, 300.0));
    assert_eq!(pages[0].1.text, "Office waffles, naïve");
    assert_eq!(pages[0].1.paths, 2, "the frame and the ellipse");
}

#[test]
fn frames_become_pages_in_reading_order() {
    let mut hidden = node(4, NodeKind::Frame, [0.0, 0.0, 9.0, 9.0]);
    hidden.visible = false;
    let root = [
        node(1, NodeKind::Frame, [0.0, 500.0, 100.0, 100.0]),
        node(2, NodeKind::Frame, [300.0, 0.0, 120.0, 200.0]),
        node(3, NodeKind::Frame, [0.0, 20.0, 110.0, 200.0]),
        hidden,
        node(5, NodeKind::Rect, [0.0, 0.0, 10.0, 10.0]),
    ];
    assert_eq!(artboards(&root), [3, 2, 1]);
    let widths: Vec<f32> = read(&export(&root, &artboards(&root)).bytes).iter().map(|p| p.0 .0).collect();
    assert_eq!(widths, [110.0, 120.0, 100.0]);
    assert_eq!(artboards(&[node(1, NodeKind::Frame, [0.0, 0.0, 9.0, -9.0])]), [1], "a damaged file");
}

#[test]
fn a_layer_far_from_the_origin_exports_the_same() {
    let mut frame = node(1, NodeKind::Frame, [0.0, 0.0, 200.0, 200.0]);
    let mut turned = node(2, NodeKind::Rect, [20.0, 30.0, 50.0, 40.0]);
    turned.rotation = 30.0;
    turned.strokes = vec![Paint::solid("#ff0000", 0.5)];
    frame.children = vec![turned, text(3, [10.0, 100.0, 180.0, 40.0], "Far")];
    let near = export(&[frame.clone()], &[1]).bytes;
    shift_subtree(&mut frame, 4e6, -8e6);
    assert!(near == export(&[frame], &[1]).bytes);
}

/// A white picture, 2 × 1 pixels.
const PHOTO: &[u8] = include_bytes!("photo.jpg");
/// A 64 × 64 picture that ends after a few bytes.
const CUT_OFF: &[u8] = include_bytes!("cut-off.png");

#[test]
fn a_photo_is_turned_the_way_the_camera_was_held() {
    let mut picture = node(1, NodeKind::Image, [0.0, 0.0, 100.0, 200.0]);
    picture.image = "photo".into();
    let corners = |orientation| {
        let file: Arc<[u8]> = with_orientation(PHOTO, orientation).into();
        let out = export_with(&[picture.clone()], &[1], &|_| Some(file.clone()));
        assert!(out.skipped.is_empty());
        read(&out.bytes)[0].1.pictures[0]
    };
    // On its side the picture fits the box exactly; upright it overflows.
    assert_eq!(corners(6), [(100, 0), (100, 200)]);
    assert_eq!(corners(1), [(-150, 0), (250, 0)]);
}

#[test]
fn damaged_and_missing_pictures_do_not_stop_the_export() {
    let mut cut = node(2, NodeKind::Image, [0.0, 0.0, 50.0, 50.0]);
    cut.image = "cut".into();
    let mut gone = node(3, NodeKind::Image, [50.0, 0.0, 50.0, 50.0]);
    gone.image = "gone".into();
    let mut frame = node(1, NodeKind::Frame, [0.0, 0.0, 100.0, 100.0]);
    frame.children = vec![cut, gone, text(4, [0.0, 60.0, 100.0, 30.0], "Still here")];
    let out = export_with(&[frame], &[1], &|key| (key == "cut").then(|| CUT_OFF.into()));
    let skipped: Vec<_> = out.skipped.iter().map(|s| (s.what, s.count)).collect();
    assert_eq!(skipped, [("pictures that can't be read", 2)]);
    assert_eq!(read(&out.bytes)[0].1.text, "Still here");
}

#[test]
fn pages_stay_within_what_acrobat_opens() {
    let out = export(&[node(1, NodeKind::Frame, [0.0, 0.0, 28_800.0, 1000.0])], &[1]);
    assert_eq!(read(&out.bytes)[0].0, (14_400.0, 500.0));
    assert_eq!(out.skipped.len(), 1);
}

#[test]
fn shadows_and_blur_become_pictures_around_the_shapes() {
    let shadow = |inner| ligma_render::Shadow { inner, x: 10.0, y: 20.0, blur: 0.0, spread: 0.0, color: "#000000".into(), opacity: 0.5 };
    let mut title = text(2, [10.0, 10.0, 100.0, 30.0], "Lifted");
    title.shadows = vec![shadow(false)];
    let mut soft = node(3, NodeKind::Rect, [50.0, 50.0, 40.0, 40.0]);
    soft.shadows = vec![shadow(false), shadow(true)];
    soft.blur = 8.0;
    let mut frame = node(1, NodeKind::Frame, [0.0, 0.0, 200.0, 200.0]);
    frame.children = vec![title, soft];
    let out = export(&[frame], &[1]);
    assert!(out.skipped.is_empty());
    let seen = &read(&out.bytes)[0].1;
    assert_eq!(seen.text, "Lifted", "what casts a shadow stays as it is");
    assert_eq!((seen.pictures.len(), seen.paths), (4, 1), "the blurred layer is a picture too");
    // The shadow lies where the layer is, moved.
    let [(x0, y0), (x1, y1)] = seen.pictures[1];
    assert!((58..=60).contains(&x0) && (68..=70).contains(&y0) && (100..=102).contains(&x1), "{x0} {y0} {x1} {y1}");
}

#[test]
fn nothing_to_export_is_an_error() {
    let mut type_ = Typesetter::new(Box::new(BundledFonts));
    assert!(export_pdf(&[], &[7], "Test", Resources { type_: &mut type_, image: &|_| None }).is_err());
}
