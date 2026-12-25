//! Imports PDFs: ones that Ligma wrote, and ones written by hand to hold what
//! other programs make.

use std::sync::Arc;

use ligma_formats::pdf_export::{export_pdf, Resources};
use ligma_formats::pdf_import::{import_pdf, is_pdf, PdfFile, PdfImport};
use ligma_render::model::*;
use ligma_render::typeset::{BundledFonts, Typesetter};

const FAMILY: &str = "Hanken Grotesk";

fn node(id: u32, kind: NodeKind, [x, y, w, h]: [f64; 4], color: &str) -> Node {
    Node { x, y, w, h, fills: vec![Paint::solid(color, 1.0)], ..Node::new(id, String::new(), kind) }
}

fn frame(id: u32, at: [f64; 4], children: Vec<Node>) -> Node {
    Node { children, ..node(id, NodeKind::Frame, at, "#ffffff") }
}

fn export(root: &[Node], pages: &[u32], image: &[u8]) -> Vec<u8> {
    let mut type_ = Typesetter::new(Box::new(BundledFonts));
    let image: Arc<[u8]> = image.into();
    export_pdf(root, pages, "Test", Resources { type_: &mut type_, image: &|_| Some(image.clone()) }).unwrap().bytes
}

fn import(bytes: Vec<u8>) -> PdfImport {
    import_pdf(bytes, &[FAMILY.to_string()]).unwrap()
}

/// A PDF of one page, 200 by 100, that draws `content`. `resources` and
/// `objects`, numbered from 5, are there for it to use.
fn pdf(content: &str, resources: &str, objects: &[&str]) -> Vec<u8> {
    let mut all = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R /Resources << {resources} >> >>"),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
    ];
    all.extend(objects.iter().map(|o| o.to_string()));
    let mut out = "%PDF-1.7\n".to_string();
    let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", all.len() + 1);
    for (i, o) in all.iter().enumerate() {
        xref += &format!("{:010} 00000 n \n", out.len());
        out += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
    }
    let start = out.len();
    out += &format!("{xref}trailer << /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF", all.len() + 1);
    out.into_bytes()
}

const HELVETICA: &str = "/Font << /F << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> /B << /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >> >>";

fn drawn(content: &str) -> PdfImport {
    import(pdf(content, HELVETICA, &[]))
}

fn layers(import: &PdfImport) -> &[Node] {
    &import.pages[0].children
}

fn shown(layers: &[Node]) -> String {
    serde_json::to_string_pretty(layers).unwrap()
}

fn skipped(import: &PdfImport) -> Vec<&'static str> {
    import.skipped.iter().map(|s| s.what).collect()
}

fn close(n: &Node, at: [f64; 4]) {
    let got = [n.x, n.y, n.w, n.h];
    assert!(got.iter().zip(at).all(|(a, b)| (a - b).abs() < 0.1), "{got:?} instead of {at:?}");
}

#[test]
fn our_own_pdf_comes_back_as_the_same_layers() {
    let mut round = node(3, NodeKind::Rect, [10.0, 10.0, 80.0, 40.0], "#336699");
    round.corner_radius = 8.0;
    let circle = node(4, NodeKind::Ellipse, [120.0, 10.0, 40.0, 40.0], "#cc0000");
    let mut title = node(5, NodeKind::Text, [10.0, 60.0, 180.0, 28.0], "#112233");
    (title.text, title.font_size) = ("Hello world".into(), 20.0);
    let mut shade = node(6, NodeKind::Rect, [10.0, 100.0, 100.0, 20.0], "#000000");
    let stop = |at, color: &str| GradientStop { position: at, color: color.into(), opacity: 1.0 };
    shade.fills[0].kind = "linear".into();
    shade.fills[0].stops = vec![stop(0.0, "#ff0000"), stop(1.0, "#0000ff")];
    let clipped = node(8, NodeKind::Ellipse, [150.0, 90.0, 80.0, 80.0], "#00aa00");
    let inner = frame(7, [120.0, 90.0, 60.0, 40.0], vec![clipped]);
    let root = [
        frame(1, [0.0, 0.0, 200.0, 150.0], vec![round, circle, title, shade, inner]),
        frame(2, [300.0, 0.0, 100.0, 50.0], vec![]),
    ];

    let art = import(export(&root, &[1, 2], &[]));
    assert!(art.skipped.is_empty() && art.missing_fonts.is_empty(), "{:?} {:?}", art.skipped, art.missing_fonts);
    let [first, second] = art.pages.as_slice() else { panic!("{} pages", art.pages.len()) };
    assert_eq!((first.name.as_str(), second.name.as_str()), ("Page 1", "Page 2"));
    close(first, [0.0, 0.0, 200.0, 150.0]);
    assert!(second.x >= 200.0 && second.y == 0.0);

    let [round, circle, title, shade, inner] = first.children.as_slice() else { panic!("{}", shown(&first.children)) };
    assert!(round.kind == NodeKind::Rect && (round.corner_radius - 8.0).abs() < 0.05);
    close(round, [10.0, 10.0, 80.0, 40.0]);
    assert!(round.fills == [Paint::solid("#336699", 1.0)]);
    assert!(circle.kind == NodeKind::Ellipse);
    close(circle, [120.0, 10.0, 40.0, 40.0]);
    assert_eq!((title.text.as_str(), title.font_size), ("Hello world", 20.0));
    assert_eq!((title.font_family.as_str(), title.text_fit), (FAMILY, TextFit::Width));
    assert_eq!(shade.fills[0].stops.len(), 2);
    assert!(inner.kind == NodeKind::Frame && inner.children.len() == 1);
    close(inner, [120.0, 90.0, 60.0, 40.0]);
}

#[test]
fn pictures_keep_their_place_and_turn() {
    let png = {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, 2, 1);
        e.set_color(png::ColorType::Rgb);
        e.write_header().unwrap().write_image_data(&[255, 0, 0, 0, 0, 255]).unwrap();
        out
    };
    let mut picture = node(2, NodeKind::Image, [50.0, 20.0, 80.0, 40.0], "#000000");
    (picture.fills, picture.image, picture.rotation) = (vec![], "x".into(), 30.0);
    let art = import(export(&[frame(1, [0.0, 0.0, 200.0, 100.0], vec![picture])], &[1], &png));
    let [n] = layers(&art) else { panic!("{}", shown(layers(&art))) };
    assert!(n.kind == NodeKind::Image && (n.rotation - 30.0).abs() < 0.1, "{}", n.rotation);
    close(n, [50.0, 20.0, 80.0, 40.0]);
    assert_eq!(art.images.iter().map(|i| &i.hash).collect::<Vec<_>>(), [&n.image]);
}

#[test]
fn scattered_letters_become_lines_and_paragraphs() {
    // Words without a space between them, kerning, and even lines.
    let art = drawn("BT /F 10 Tf 12 TL 10 80 Td [(Hel) 20 (lo) -300 (there)] TJ T* (second line) Tj T* (third) Tj ET");
    let [n] = layers(&art) else { panic!("{}", shown(layers(&art))) };
    assert_eq!((n.text.as_str(), n.text_align.as_str()), ("Hello there\nsecond line\nthird", "left"));
    assert!((n.line_height - 1.2).abs() < 0.001 && (n.h - 36.0).abs() < 0.01);
    // The first baseline is 20 below the top of the page.
    assert!((n.y + (0.1 + 0.8) * 10.0 - 20.0).abs() < 0.01, "{}", n.y);
    assert_eq!(art.missing_fonts, ["Helvetica"]);
}

#[test]
fn letter_spacing_is_not_mistaken_for_words() {
    let art = drawn("BT /B 10 Tf 3 Tc 10 80 Td (WIDE TITLE) Tj ET");
    let [n] = layers(&art) else { panic!("{}", shown(layers(&art))) };
    assert_eq!((n.text.as_str(), n.letter_spacing, n.font_weight), ("WIDE TITLE", 0.3, 700));
}

#[test]
fn columns_stay_apart_and_styles_share_a_line() {
    let art = drawn("BT /F 10 Tf 10 80 Td (left) Tj 100 0 Td (right) Tj ET BT /F 10 Tf 10 40 Td (some ) Tj /B 10 Tf (bold) Tj ET");
    let texts: Vec<&str> = layers(&art).iter().map(|n| n.text.as_str()).collect();
    assert_eq!(texts, ["left", "right", "some bold"]);
    let columns = drawn("BT /F 10 Tf 10 80 Td (M20         8.0) Tj ET");
    assert_eq!(layers(&columns).iter().map(|n| n.text.as_str()).collect::<Vec<_>>(), ["M20", "8.0"]);
    let [span] = layers(&art)[2].spans.as_slice() else { panic!() };
    assert_eq!((span.start, span.len, span.weight), (5, 4, 700));
}

#[test]
fn clips_turn_into_the_simplest_thing_that_looks_the_same() {
    // Nothing is cut off.
    let art = drawn("q 0 0 100 100 re W n 1 0 0 rg 10 10 20 20 re f Q");
    assert!(matches!(layers(&art), [n] if n.kind == NodeKind::Rect));
    // A color shows through a round clip.
    let circle = "80 50 m 80 66.57 66.57 80 50 80 c 33.43 80 20 66.57 20 50 c 20 33.43 33.43 20 50 20 c 66.57 20 80 33.43 80 50 c h";
    let art = drawn(&format!("q {circle} W n 1 0 0 rg -50 -50 200 200 re f Q"));
    let [n] = layers(&art) else { panic!("{}", shown(layers(&art))) };
    assert!(n.kind == NodeKind::Ellipse && n.fills[0].color == "#ff0000", "{}", shown(layers(&art)));
    // Two layers in a box that cuts both off.
    let art = drawn("q 10 10 50 50 re W n 1 0 0 rg 0 0 40 40 re f 0 1 0 rg 30 30 60 20 re f Q");
    let [n] = layers(&art) else { panic!("{}", shown(layers(&art))) };
    assert!(n.kind == NodeKind::Frame && n.children.len() == 2);
    close(n, [10.0, 40.0, 50.0, 50.0]);
}

#[test]
fn a_backdrop_becomes_the_color_of_the_page() {
    let art = drawn("0 0 1 rg 0 0 200 100 re f 1 g 10 10 20 20 re f");
    assert!(art.pages[0].fills == [Paint::solid("#0000ff", 1.0)]);
    assert_eq!(layers(&art).len(), 1);
}

#[test]
fn fill_and_stroke_of_one_shape_are_one_layer() {
    let art = drawn("1 0 0 rg 10 10 50 30 re f 0 0 1 RG 4 w [6 2] 0 d 1 J 10 10 50 30 re S");
    let [n] = layers(&art) else { panic!("{}", shown(layers(&art))) };
    assert_eq!((n.fills.len(), n.strokes.len(), n.stroke_weight), (1, 1, 4.0));
    assert_eq!(n.dashes, [6.0, 2.0]);
}

#[test]
fn named_layers_and_groups_survive() {
    let art = import(pdf(
        "/OC /L1 BDC 1 0 0 rg 10 10 20 20 re f 0 1 0 rg 50 10 20 20 re f EMC /Half gs /Form Do",
        "/Properties << /L1 << /Type /OCG /Name (Artwork) >> >> /ExtGState << /Half << /ca 0.5 >> >> /XObject << /Form 5 0 R >>",
        &["<< /Type /XObject /Subtype /Form /BBox [0 0 200 100] /Group << /S /Transparency >> /Length 53 >>\nstream\n\
           0 0 1 rg 100 10 20 20 re f 0 0 0 rg 130 10 20 20 re f\nendstream"],
    ));
    let [named, half] = layers(&art) else { panic!("{}", shown(layers(&art))) };
    assert_eq!((named.name.as_str(), named.children.len()), ("Artwork", 2));
    assert_eq!((half.opacity, half.children.len()), (0.5, 2));
}

#[test]
fn what_is_lost_is_named() {
    let art = drawn("BT /F 10 Tf 3 Tr 10 80 Td (hidden) Tj (hidden) Tj ET");
    assert!(layers(&art).is_empty());
    assert_eq!(skipped(&art), ["pages with invisible text"]);
    assert_eq!(art.skipped[0].count, 1);
}

#[test]
fn files_without_artwork_say_why() {
    let error = |bytes: &[u8]| import_pdf(bytes.to_vec(), &[]).err().unwrap();
    assert!(error(b"%!PS-Adobe-3.0 EPSF-3.0").contains("PostScript"));
    assert!(error(b"hello").contains("isn't a PDF"));
    assert!(error(b"").contains("isn't a PDF"));
    assert!(error(b"%PDF-1.7 and nothing else").contains("damaged"));
    let notice = pdf("BT /F 10 Tf 10 80 Td (This is an Adobe Illustrator file that was saved without PDF Content.) Tj ET", HELVETICA, &[]);
    assert!(error(&notice).contains("PDF Compatible"));
    assert!(is_pdf(b"\n%PDF-1.4"));
}

#[test]
fn numbers_no_document_can_hold_are_left_out() {
    let huge = "9".repeat(60);
    let art = drawn(&format!(
        "1 0 0 rg {huge} 0 10 10 re f 0 0 {huge} {huge} re f {huge} 0 0 {huge} 0 0 cm 1 1 1 1 re f \
         0 0 0 0 0 0 cm 5 5 5 5 re f BT /F {huge} Tf (x) Tj /F 0 Tf (y) Tj ET"
    ));
    let json = serde_json::to_string(&art.pages).unwrap();
    assert!(serde_json::from_str::<Vec<Node>>(&json).is_ok());
}

#[test]
fn hostile_files_end_in_time() {
    // A drawing that draws itself, groups without end, and an enormous picture.
    let form = |content: &str| {
        format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 200 100] /Resources << /XObject << /X 5 0 R /Y 5 0 R >> >> /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        )
    };
    let itself = form("/X Do /Y Do 0 0 5 5 re f");
    let bomb = "<< /Type /XObject /Subtype /Image /Width 200000 /Height 200000 /BitsPerComponent 8 /ColorSpace /DeviceRGB /Length 1 >>\nstream\nx\nendstream";
    let resources = "/XObject << /X 5 0 R >>";
    import(pdf("/X Do", resources, &[&itself]));
    let art = import(pdf("100 0 0 100 0 0 cm /X Do", resources, &[bomb]));
    assert!(layers(&art).is_empty() && !art.skipped.is_empty(), "{:?}", art.skipped);
    let deep = "q 1 1 190 90 re W n 0 0 50 50 re f ".repeat(20_000);
    drawn(&deep);
    drawn(&"/A BMC ".repeat(50_000));
    drawn(&"[".repeat(100_000));
    drawn(&"<<".repeat(100_000));
    for content in ["/X Do", &deep] {
        let file = pdf(content, resources, &[&itself]);
        PdfFile::open(file).unwrap().thumbnail(0, 200).unwrap();
    }
}

#[test]
fn damaged_files_never_take_the_app_down() {
    let whole = export(
        &[frame(1, [0.0, 0.0, 200.0, 100.0], vec![
            node(2, NodeKind::Ellipse, [10.0, 10.0, 50.0, 50.0], "#ff0000"),
            Node { text: "Some words".into(), ..node(3, NodeKind::Text, [10.0, 60.0, 100.0, 30.0], "#000000") },
        ])],
        &[1],
        &[],
    );
    let plain = pdf("q 10 10 50 50 re W n BT /F 10 Tf 10 20 Td (Some words) Tj ET Q", HELVETICA, &[]);
    for file in [whole, plain] {
        for cut in 1..60 {
            let _ = import_pdf(file[..file.len() * cut / 60].to_vec(), &[]);
        }
        // The same damage every time: a small linear congruential generator.
        let mut seed = 7u32;
        let mut next = |below: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as usize % below
        };
        for _ in 0..150 {
            let mut bad = file.clone();
            for _ in 0..1 + next(20) {
                let at = next(bad.len());
                bad[at] = next(256) as u8;
            }
            if let Ok(file) = PdfFile::open(bad) {
                file.thumbnail(0, 100);
                let _ = file.import(&[0], &[]);
            }
        }
    }
}

#[test]
fn fonts_the_file_only_names_are_told_apart() {
    let font = |name: &str| format!("<< /Type /Font /Subtype /Type1 /BaseFont /{name} >>");
    let fonts = format!("/Font << /A {} /B {} >>", font("Kalam-Bold"), font("NoSuchFont"));
    let art = import(pdf("BT /A 12 Tf 20 80 Td (Hello) Tj ET BT /B 12 Tf 100 20 Td (World) Tj ET", &fonts, &[]));
    let found: Vec<_> = layers(&art).iter().map(|n| (n.font_family.as_str(), n.font_weight)).collect();
    assert_eq!(found, [("Kalam", 700), ("No Such Font", 400)]);
    assert_eq!(art.missing_fonts, ["Kalam", "No Such Font"]);
}

#[test]
fn chosen_pages_come_in_rows_and_have_previews() {
    let colors = ["#ff0000", "#00ff00", "#0000ff"];
    let ids: Vec<u32> = (1..=13).collect();
    let pages: Vec<Node> = ids
        .iter()
        .map(|&id| frame(id, [0.0, 0.0, 200.0, 100.0], vec![
            node(id + 100, NodeKind::Rect, [0.0, 0.0, 100.0, 100.0], colors[id as usize % 3]),
        ]))
        .collect();
    let file = PdfFile::open(export(&pages, &ids, &[])).unwrap();
    assert_eq!(file.sizes(), vec![(200.0, 100.0); 13]);

    let import = |pages: &[usize]| file.import(pages, &[]);
    let two = import(&[4, 11]).unwrap();
    let names: Vec<&str> = two.pages.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Page 5", "Page 12"]);
    let all = import(&(0..13).collect::<Vec<_>>()).unwrap().pages;
    assert_eq!(all[9].y, 0.0);
    assert_eq!((all[10].x, all[10].y), (0.0, 180.0), "the eleventh starts a row");
    assert!(import(&[13]).is_err());

    // Page 2 is blue on the left and white on the right.
    let small = file.thumbnail(1, 60).unwrap();
    assert_eq!((small.width, small.height), (60, 30));
    let at = |x: usize| &small.rgba[(15 * 60 + x) * 4..][..4];
    assert_eq!((at(10), at(50)), (&[0, 0, 255, 255][..], &[255; 4][..]));
    assert!(file.thumbnail(13, 60).is_none());
}
