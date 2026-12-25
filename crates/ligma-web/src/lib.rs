//! WebAssembly bindings: the editor engine as a JavaScript class. Every
//! method forwards to [`ligma_editor::Engine`]; drawing goes through a 2D
//! canvas painter.

mod canvas;

use canvas::{Cache, CanvasMeasure, CanvasPainter};
use ligma_editor::{Mirror, Mods, Update, FRAME_SIZES};
use ligma_render::text::text_size;
use ligma_render::{Affine, Painter};
use std::cell::RefCell;
use wasm_bindgen::prelude::*;
use web_sys::CanvasRenderingContext2d;

/// Reads which pages of a file someone typed, such as `1-10, 12`. They count
/// from 0 in the answer. Throws a message for the user.
#[wasm_bindgen]
pub fn parse_pages(typed: &str, count: usize) -> Result<Vec<usize>, JsError> {
    ligma_editor::parse_pages(typed, count).map_err(|e| JsError::new(&e))
}

/// The shortest way to type pages, which count from 0 and are in order.
#[wasm_bindgen]
pub fn pages_text(pages: Vec<usize>) -> String {
    ligma_editor::pages_text(&pages)
}

/// How many pages can be opened at a time.
#[wasm_bindgen]
pub fn max_pages() -> usize {
    ligma_editor::MAX_PAGES
}

#[wasm_bindgen]
pub struct Engine {
    inner: ligma_editor::Engine,
    /// The last canvas drawn to, kept for measuring text during SVG export.
    ctx: RefCell<Option<CanvasRenderingContext2d>>,
    cache: Cache,
    /// The layers that React has.
    mirror: Mirror,
}

#[wasm_bindgen]
impl Engine {
    #[wasm_bindgen(constructor)]
    #[allow(clippy::new_without_default)]
    pub fn new() -> Engine {
        console_error_panic_hook::set_once();
        let mut inner = ligma_editor::Engine::new();
        let cache = Cache::default();
        if let Some(measure) = CanvasMeasure::new(&cache.widths) {
            inner.set_measure(Box::new(measure));
        }
        Engine { inner, ctx: RefCell::new(None), cache, mirror: Mirror::default() }
    }

    pub fn render(&self, ctx: &CanvasRenderingContext2d, width: f64, height: f64, dpr: f64) {
        if self.ctx.borrow().is_none() {
            *self.ctx.borrow_mut() = Some(ctx.clone());
        }
        let _ = ctx.set_transform(dpr, 0.0, 0.0, dpr, 0.0, 0.0);
        self.inner.render(&mut CanvasPainter::new(ctx, &self.cache), width, height);
        ctx.set_global_alpha(1.0);
    }

    /// Draws all layers as large as they fit, without anything around them.
    pub fn render_preview(&self, ctx: &CanvasRenderingContext2d, w: f64, h: f64, margin: f64, dpr: f64) {
        let _ = ctx.set_transform(dpr, 0.0, 0.0, dpr, 0.0, 0.0);
        self.inner.render_preview(&mut CanvasPainter::new(ctx, &self.cache), w, h, margin);
        ctx.set_global_alpha(1.0);
    }

    /// Fonts have arrived, so texts may be wider or narrower than they were.
    pub fn fonts_changed(&mut self) {
        self.cache.widths.clear();
        self.inner.fonts_changed();
    }

    /// Width and height of one node's export at 1×, strokes included.
    pub fn export_size(&self, id: u32) -> Vec<f64> {
        self.inner.export_size(id).map_or(Vec::new(), |(w, h)| vec![w, h])
    }

    /// Renders one node's subtree at `scale` into a context whose canvas has
    /// the export's size times `scale`, rounded up. Transparent background; no
    /// selection chrome.
    pub fn render_export(&self, ctx: &CanvasRenderingContext2d, id: u32, scale: f64) {
        let mut p = CanvasPainter::new(ctx, &self.cache);
        p.push_transform(Affine::IDENTITY);
        self.inner.render_export(&mut p, id, scale);
        p.pop();
    }

    /// The document's frames in reading order, for exporting them as pages.
    pub fn artboards(&self) -> Vec<u32> {
        ligma_render::tree::artboards(self.inner.nodes())
    }

    /// Serializes one node's subtree as a standalone SVG document.
    pub fn export_svg(&self, id: u32) -> String {
        match &*self.ctx.borrow() {
            Some(ctx) => {
                ctx.save();
                let svg = self.inner.export_svg(id, &mut CanvasPainter::new(ctx, &self.cache));
                ctx.restore();
                svg
            }
            // Nothing drawn yet, so nothing to measure with.
            None => self.inner.export_svg(id, &mut ligma_render::svg::NoWrap),
        }
    }

    /// Adds an SVG's artwork, centered on a world point, as one undo step.
    /// Returns `{ id, skipped: [{ what, count }], images: [{ hash, mime,
    /// bytes }] }`; the caller stores the images. Throws a message for the
    /// user when the file can't be imported.
    pub fn import_svg(&mut self, svg: &str, name: &str, x: f64, y: f64) -> Result<JsValue, JsValue> {
        let imported = match &*self.ctx.borrow() {
            Some(ctx) => {
                ctx.save();
                let r = self.inner.import_svg(svg, name, x, y, &mut CanvasPainter::new(ctx, &self.cache));
                ctx.restore();
                r
            }
            None => self.inner.import_svg(svg, name, x, y, &mut ligma_render::svg::NoWrap),
        }
        .map_err(|message| JsValue::from(js_sys::Error::new(&message)))?;

        let object = |fields: &[(&str, JsValue)]| -> Result<JsValue, JsValue> {
            let o = js_sys::Object::new();
            for (key, value) in fields {
                js_sys::Reflect::set(&o, &JsValue::from(*key), value)?;
            }
            Ok(o.into())
        };
        let skipped = js_sys::Array::new();
        for s in &imported.skipped {
            skipped.push(&object(&[("what", s.what.into()), ("count", (s.count as f64).into())])?);
        }
        let images = js_sys::Array::new();
        for i in &imported.images {
            images.push(&object(&[
                ("hash", i.hash.as_str().into()),
                ("mime", i.mime.into()),
                ("bytes", js_sys::Uint8Array::from(i.bytes.as_slice()).into()),
            ])?);
        }
        object(&[("id", imported.id.into()), ("skipped", skipped.into()), ("images", images.into())])
    }

    /// Adds pages that another module read from a file, as JSON layers, near
    /// a world point and in view, as one undo step. Throws a message for the
    /// user when that can't be done.
    pub fn import_pages(&mut self, pages: &str, name: &str, x: f64, y: f64, vw: f64, vh: f64) -> Result<Vec<u32>, JsValue> {
        let error = |message: &str| JsValue::from(js_sys::Error::new(message));
        let pages = serde_json::from_str(pages).map_err(|_| error("It has something in it that Ligma can't store."))?;
        self.inner.import_pages(pages, name, (x, y), (vw, vh)).map_err(|message| error(&message))
    }

    pub fn generation(&self) -> u32 {
        self.inner.generation()
    }

    /// Bumped only by document mutations (never hover/selection/camera);
    /// the autosave debounce keys off this.
    pub fn doc_generation(&self) -> u32 {
        self.inner.doc_generation()
    }

    pub fn scene(&self) -> String {
        self.inner.scene()
    }

    /// The scene without its layers.
    pub fn view(&self) -> String {
        self.inner.view()
    }

    /// The layers that changed since the last call; see
    /// [`ligma_editor::Engine::changes`].
    pub fn changes(&mut self) -> String {
        self.inner.changes(&mut self.mirror)
    }

    /// What kind of layer an id stands for.
    pub fn kind(&self, id: u32) -> Option<String> {
        let node = ligma_render::tree::find_node(self.inner.nodes(), id)?;
        Some(serde_json::to_value(node.kind).ok()?.as_str()?.to_string())
    }

    pub fn to_json(&self) -> String {
        self.inner.to_json()
    }

    /// Loads a document, migrating older formats forward as needed.
    pub fn load_json(&mut self, json: &str) -> bool {
        self.inner.load_json(json)
    }

    /// Merges a version that was saved elsewhere into the open document.
    /// `base` is the version this document's own changes started from.
    /// Returns "same" if the document now equals that version, "ahead" if it
    /// has changes to save, "busy" in the middle of a drag or text edit, and
    /// "unreadable" if a newer app saved it.
    pub fn update(&mut self, base: &str, theirs: &str) -> String {
        match self.inner.update(base, theirs) {
            Update::Same => "same",
            Update::Ahead => "ahead",
            Update::Busy => "busy",
            Update::Unreadable => "unreadable",
        }
        .to_string()
    }

    /// Replaces the contents with an earlier version, as one undo step.
    pub fn replace_document(&mut self, json: &str) -> bool {
        self.inner.replace_document(json)
    }

    pub fn conflict_count(&self) -> usize {
        self.inner.conflict_count()
    }

    /// Unsettled conflicts as JSON: `[{ id, name, what, mine, theirs, keptMine }]`.
    pub fn conflicts(&self) -> String {
        self.inner.conflicts()
    }

    pub fn settle_conflict(&mut self, index: usize, mine: bool) {
        self.inner.settle_conflict(index, mine)
    }

    pub fn dismiss_conflicts(&mut self) {
        self.inner.dismiss_conflicts()
    }

    pub fn set_tool(&mut self, tool: &str) {
        self.inner.set_tool(tool)
    }

    /// True while a pen path is being drawn (anchors placed, not committed).
    pub fn pen_active(&self) -> bool {
        self.inner.pen_active()
    }

    /// Commits the in-progress pen path as an open path (Enter/Escape).
    pub fn pen_commit(&mut self) {
        self.inner.pen_commit()
    }

    pub fn enter_path_edit(&mut self, id: u32) {
        self.inner.enter_path_edit(id)
    }

    pub fn exit_path_edit(&mut self) {
        self.inner.exit_path_edit()
    }

    pub fn path_edit_active(&self) -> bool {
        self.inner.path_edit_active()
    }

    /// Double-click on an anchor while editing toggles corner <-> smooth.
    /// Returns false when no anchor sits under the (screen-space) point.
    pub fn path_toggle_anchor(&mut self, sx: f64, sy: f64) -> bool {
        self.inner.path_toggle_anchor(sx, sy)
    }

    /// `ctrl` (Cmd on mac) disables snapping for pixel-perfect placement.
    pub fn pointer_down(&mut self, sx: f64, sy: f64, shift: bool, alt: bool, ctrl: bool) {
        self.inner.pointer_down(sx, sy, shift, alt, ctrl)
    }

    /// `ctrl` (Cmd on mac) disables snapping for pixel-perfect movement.
    /// `alt` draws and resizes from the middle, and shows distances.
    pub fn pointer_move(&mut self, sx: f64, sy: f64, shift: bool, ctrl: bool, alt: Option<bool>) {
        self.inner.pointer_move_with(sx, sy, Mods { shift, alt: alt.unwrap_or(false), ctrl })
    }

    /// Puts back what is being dragged. Returns whether anything was.
    pub fn cancel_drag(&mut self) -> bool {
        self.inner.cancel_drag()
    }

    pub fn pointer_up(&mut self) {
        self.inner.pointer_up()
    }

    /// Returns a CSS cursor for the current pointer position.
    pub fn cursor(&self, sx: f64, sy: f64) -> String {
        self.inner.cursor(sx, sy)
    }

    pub fn wheel(&mut self, dx: f64, dy: f64, zooming: bool, cx: f64, cy: f64) {
        self.inner.wheel(dx, dy, zooming, cx, cy)
    }

    pub fn set_zoom(&mut self, zoom: f64, cx: f64, cy: f64) {
        self.inner.set_zoom(zoom, cx, cy)
    }

    /// Fits the canvas to a light or a dark app from the next time it is drawn.
    pub fn set_dark(&self, dark: bool) {
        self.inner.set_dark(dark)
    }

    pub fn zoom(&self) -> f64 {
        self.inner.zoom()
    }

    pub fn zoom_to_fit(&mut self, vw: f64, vh: f64) {
        self.inner.zoom_to_fit(vw, vh)
    }

    pub fn select(&mut self, id: u32, shift: bool) {
        self.inner.select(id, shift)
    }

    pub fn select_all(&mut self) {
        self.inner.select_all()
    }

    /// Selects these layers, in the order they are stacked.
    pub fn set_selection(&mut self, ids: &[u32]) {
        self.inner.set_selection(ids)
    }

    /// Selects what the selected layers hold. Returns whether that is anything.
    pub fn select_children(&mut self) -> bool {
        self.inner.select_children()
    }

    /// Selects what holds the selected layers.
    pub fn select_parent(&mut self) -> bool {
        self.inner.select_parent()
    }

    /// Selects the next layer down or up beside the selection.
    pub fn select_sibling(&mut self, down: bool) -> bool {
        self.inner.select_sibling(down)
    }

    pub fn zoom_to_selection(&mut self, vw: f64, vh: f64) {
        self.inner.zoom_to_selection(vw, vh)
    }

    pub fn clear_selection(&mut self) {
        self.inner.clear_selection()
    }

    pub fn set_field(&mut self, id: u32, field: &str, value: f64) {
        self.inner.set_field(id, field, value)
    }

    /// Everything until `end_together` is one undo step.
    pub fn begin_together(&mut self) {
        self.inner.begin_together()
    }

    pub fn end_together(&mut self) {
        self.inner.end_together()
    }

    pub fn begin_edit(&mut self) {
        self.inner.begin_edit()
    }

    pub fn set_field_live(&mut self, id: u32, field: &str, value: f64) {
        self.inner.set_field_live(id, field, value)
    }

    pub fn commit_edit(&mut self) {
        self.inner.commit_edit()
    }

    pub fn add_paint(&mut self, id: u32, kind: &str) {
        self.inner.add_paint(id, kind)
    }

    pub fn remove_paint(&mut self, id: u32, kind: &str, index: usize) {
        self.inner.remove_paint(id, kind, index)
    }

    pub fn update_paint(&mut self, id: u32, kind: &str, index: usize, color: &str, opacity: f64) {
        self.inner.update_paint(id, kind, index, color, opacity)
    }

    /// Live paint update during a color-picker drag: no undo snapshot —
    /// wrap the gesture in begin_edit/commit_edit so it coalesces into a
    /// single undo step (same contract as set_field_live).
    pub fn update_paint_live(&mut self, id: u32, kind: &str, index: usize, color: &str, opacity: f64) {
        self.inner.update_paint_live(id, kind, index, color, opacity)
    }

    /// Turns fills[index] into a gradient ("linear" or "radial").
    /// `stops_json` is a JSON array of { position, color }; fewer than
    /// two stops are rejected.
    /// Gives layers the first one's "fills" or "strokes".
    pub fn share_paints(&mut self, ids: &[u32], kind: &str) {
        self.inner.share_paints(ids, kind)
    }

    pub fn add_shadow(&mut self, id: u32, inner: bool) {
        self.inner.add_shadow(id, inner)
    }

    pub fn remove_shadow(&mut self, id: u32, index: usize) {
        self.inner.remove_shadow(id, index)
    }

    /// Replaces a shadow, given as JSON like in the scene. Its numbers are
    /// also fields such as `shadow.0.blur`.
    pub fn set_shadow(&mut self, id: u32, index: usize, json: &str) {
        if let Ok(shadow) = serde_json::from_str(json) {
            self.inner.set_shadow(id, index, shadow);
        }
    }

    /// As `set_shadow`, between `begin_edit` and `commit_edit`.
    pub fn set_shadow_live(&mut self, id: u32, index: usize, json: &str) {
        if let Ok(shadow) = serde_json::from_str(json) {
            self.inner.set_shadow_live(id, index, shadow);
        }
    }

    /// The sizes `add_frame` is offered with, as JSON.
    pub fn frame_sizes(&self) -> String {
        serde_json::to_string(FRAME_SIZES).unwrap_or_default()
    }

    /// Adds a frame in the middle of a view of this size, or beside the last
    /// one if that spot is taken.
    pub fn add_frame(&mut self, name: &str, w: f64, h: f64, vw: f64, vh: f64) -> u32 {
        self.inner.add_frame(name, w, h, vw, vh)
    }

    pub fn set_frame_size(&mut self, id: u32, w: f64, h: f64) {
        self.inner.set_frame_size(id, w, h)
    }

    /// How a text's box follows its text: "fixed", "height" or "width".
    pub fn set_text_fit(&mut self, id: u32, fit: &str) {
        self.inner.set_text_fit(id, fit)
    }

    /// Gives a whole text one weight, also the words that had their own.
    pub fn set_font_weight(&mut self, id: u32, weight: u16) {
        let len = self.inner.node(id).map_or(0, |n| n.text.chars().count());
        self.inner.together(|e| {
            e.set_field(id, "fontWeight", f64::from(weight));
            e.set_span_weight(id, 0, len, 0);
        });
    }

    /// Width and height of a text's lines, which its box can differ from.
    pub fn text_size(&self, id: u32) -> Vec<f64> {
        let size = self.inner.node(id).zip(CanvasMeasure::new(&self.cache.widths)).map(|(n, mut m)| text_size(n, &mut m));
        size.map_or(Vec::new(), |(w, h)| vec![w, h])
    }

    pub fn set_paint_gradient(&mut self, id: u32, index: usize, kind: &str, angle: f64, stops_json: &str) {
        self.inner.set_paint_gradient(id, index, kind, angle, stops_json)
    }

    /// Live gradient update during a handle drag: no undo snapshot —
    /// wrap the gesture in begin_edit/commit_edit (same contract as
    /// set_field_live).
    pub fn set_paint_gradient_live(&mut self, id: u32, index: usize, kind: &str, angle: f64, stops_json: &str) {
        self.inner.set_paint_gradient_live(id, index, kind, angle, stops_json)
    }

    /// Sets a node's stroke `cap`, `join` or `dashes` (a list like "4 2").
    pub fn set_stroke_style(&mut self, id: u32, field: &str, value: &str) {
        self.inner.set_stroke_style(id, field, value)
    }

    /// Sets a node's blend mode (one of the CSS blend modes; "normal"
    /// resets). Unknown values are ignored.
    pub fn set_blend_mode(&mut self, id: u32, mode: &str) {
        self.inner.set_blend_mode(id, mode)
    }

    pub fn set_font_family(&mut self, id: u32, family: &str) {
        self.inner.set_font_family(id, family)
    }

    pub fn set_text_align(&mut self, id: u32, align: &str) {
        self.inner.set_text_align(id, align)
    }

    pub fn set_text_valign(&mut self, id: u32, valign: &str) {
        self.inner.set_text_valign(id, valign)
    }

    pub fn set_visible(&mut self, id: u32, visible: bool) {
        self.inner.set_visible(id, visible)
    }

    pub fn set_locked(&mut self, id: u32, locked: bool) {
        self.inner.set_locked(id, locked)
    }

    pub fn set_name(&mut self, id: u32, name: &str) {
        self.inner.set_name(id, name)
    }

    pub fn set_text(&mut self, id: u32, text: &str) {
        self.inner.set_text(id, text)
    }

    /// Replaces a text node's content and spans together, as one undo
    /// step — the styled inline editor commits through this. Hostile
    /// span payloads (oversized, markup-bearing) are dropped per span.
    pub fn set_text_styled(&mut self, id: u32, text: &str, spans_json: &str) {
        self.inner.set_text_styled(id, text, spans_json)
    }

    /// Toggles bold/italic over a char range of a text node. Spans are
    /// rebuilt from a per-char style map, so overlaps merge and split
    /// cleanly no matter how ranges are applied.
    pub fn set_span_style(&mut self, id: u32, start: usize, len: usize, field: &str, on: bool) {
        self.inner.set_span_style(id, start, len, field, on)
    }

    /// Sets (or clears, with "") the fill-color override on a char range.
    pub fn set_span_color(&mut self, id: u32, start: usize, len: usize, color: &str) {
        self.inner.set_span_color(id, start, len, color)
    }

    /// Sets (or clears, with 0) the font-size override on a char range.
    pub fn set_span_size(&mut self, id: u32, start: usize, len: usize, size: f64) {
        self.inner.set_span_size(id, start, len, size)
    }

    /// Sets (or clears, with "") the font-family override on a char range.
    pub fn set_span_family(&mut self, id: u32, start: usize, len: usize, family: &str) {
        self.inner.set_span_family(id, start, len, family)
    }

    /// Groups the selection. All selected nodes must share a parent list;
    /// the group lands at the topmost member's z-position.
    pub fn group_selection(&mut self) {
        self.inner.group_selection()
    }

    /// Dissolves selected groups, splicing children back in place.
    pub fn ungroup_selection(&mut self) {
        self.inner.ungroup_selection()
    }

    /// Merges the selected shapes into one path node whose contours fill
    /// under the even-odd rule (overlaps become holes — Figma's classic
    /// flatten look). Open paths are closed; text and images are skipped.
    pub fn flatten_selection(&mut self) {
        self.inner.flatten_selection()
    }

    /// Pairwise pathfinder op on exactly two selected shapes: "union",
    /// "subtract" (top shape removed from the bottom one) or "intersect".
    /// Operates on the flattened outer outlines; the result is a
    /// multi-contour even-odd path, so holes and split pieces both work.
    pub fn boolean_selection(&mut self, op: &str) {
        self.inner.boolean_selection(op)
    }

    /// Converts each selected shape's stroke into a filled ring path
    /// (outer + inner offset contours under the even-odd rule). The new
    /// path is filled with the first stroke paint; the body fill is gone.
    pub fn outline_stroke(&mut self) {
        self.inner.outline_stroke()
    }

    /// Wraps the selection in a new frame sized to its bounding box.
    /// All selected nodes must share a parent list (like grouping).
    pub fn frame_selection(&mut self) {
        self.inner.frame_selection()
    }

    /// Converts the selection into a component (a reusable master).
    pub fn create_component(&mut self) {
        self.inner.create_component()
    }

    /// Places an instance of the selected component beside it.
    pub fn create_instance(&mut self) {
        self.inner.create_instance()
    }

    pub fn can_align(&self) -> bool {
        self.inner.can_align()
    }

    /// Aligns selected nodes within their joint bounding box, or a
    /// single one within its frame.
    /// Modes: left, hcenter, right, top, vcenter, bottom.
    pub fn align_selection(&mut self, mode: &str) {
        self.inner.align_selection(mode)
    }

    /// Distributes 3+ selected nodes with equal gaps along an axis ("h"/"v").
    pub fn distribute_selection(&mut self, axis: &str) {
        self.inner.distribute_selection(axis)
    }

    /// Solid colors used anywhere in the document (fills, strokes,
    /// gradient stops, text span colors), most frequent first, as a JSON
    /// array of hex strings. Feeds the picker's "document colors" row.
    pub fn document_colors(&self) -> String {
        self.inner.document_colors()
    }

    /// Marks a node as being edited in an overlay; rendering skips it.
    /// Pass 0 to clear.
    pub fn set_editing_node(&mut self, id: u32) {
        self.inner.set_editing_node(id)
    }

    /// The frame whose name label sits under a screen-space point.
    pub fn frame_label_at(&self, sx: f64, sy: f64) -> Option<u32> {
        self.inner.frame_label_at(sx, sy)
    }

    pub fn delete_selection(&mut self) {
        self.inner.delete_selection()
    }

    pub fn duplicate_selection(&mut self) {
        self.inner.duplicate_selection()
    }

    /// Places an uploaded image as a new node (world coordinates) and
    /// selects it.
    pub fn add_image(&mut self, hash: &str, x: f64, y: f64, w: f64, h: f64) -> u32 {
        self.inner.add_image(hash, x, y, w, h)
    }

    /// Adds a text with its box at (x, y). It wraps when it is wider than `w`.
    pub fn add_text(&mut self, text: &str, x: f64, y: f64, w: f64, h: f64) -> u32 {
        self.inner.add_text(text, x, y, w, h)
    }

    /// Moves a node to a new parent (0 = the root list), inserted before
    /// the sibling `before` in that parent's child list (0 = append, i.e.
    /// topmost). Children keep absolute coordinates, so nothing shifts.
    pub fn reparent(&mut self, id: u32, parent: u32, before: u32) {
        self.inner.reparent(id, parent, before)
    }

    /// Reparents several nodes in one undo step, preserving their order
    /// (the outliner drags whole selections). Invalid moves are skipped.
    pub fn reparent_many(&mut self, ids: &[u32], parent: u32, before: u32) {
        self.inner.reparent_many(ids, parent, before)
    }

    /// Copies the selection into the engine's internal clipboard.
    pub fn copy_selection(&mut self) {
        self.inner.copy_selection()
    }

    pub fn cut_selection(&mut self) {
        self.inner.cut_selection()
    }

    /// Pastes clipboard contents at a cascading offset, selecting the copies.
    pub fn paste_clipboard(&mut self) {
        self.inner.paste_clipboard()
    }

    /// Pastes into the selected frame, or somewhere in the `vw` by `vh` view.
    pub fn paste_in_view(&mut self, vw: f64, vh: f64) {
        self.inner.paste_in_view(vw, vh)
    }

    pub fn clipboard_len(&self) -> usize {
        self.inner.clipboard_len()
    }

    /// The copied layers as a document, for the browser's clipboard.
    pub fn clipboard_json(&self) -> String {
        self.inner.clipboard_json()
    }

    /// Takes layers copied in another tab. Returns whether it could.
    pub fn set_clipboard_json(&mut self, json: &str) -> bool {
        self.inner.set_clipboard_json(json)
    }

    /// Pastes layers where they were copied.
    pub fn paste_in_place(&mut self) {
        self.inner.paste_in_place()
    }

    pub fn copy_style(&mut self) {
        self.inner.copy_style()
    }

    pub fn can_paste_style(&self) -> bool {
        self.inner.can_paste_style()
    }

    pub fn paste_style(&mut self) {
        self.inner.paste_style()
    }

    pub fn flip_selection(&mut self, sideways: bool) {
        self.inner.flip_selection(sideways);
    }

    pub fn bring_forward(&mut self) {
        self.inner.bring_forward()
    }

    pub fn send_backward(&mut self) {
        self.inner.send_backward()
    }

    pub fn bring_to_front(&mut self) {
        self.inner.bring_to_front()
    }

    pub fn send_to_back(&mut self) {
        self.inner.send_to_back()
    }

    /// Topmost node under a screen-space point (for context menus).
    pub fn node_at(&self, sx: f64, sy: f64) -> Option<u32> {
        self.inner.node_at(sx, sy)
    }

    /// Double-click "deep select": narrows the selection one container
    /// level along the hit chain under a screen point (group → child →
    /// grandchild…, Figma-style). Returns false at a leaf so callers can
    /// fall through to text or path editing.
    pub fn deep_select(&mut self, sx: f64, sy: f64) -> bool {
        self.inner.deep_select(sx, sy)
    }

    pub fn nudge(&mut self, dx: f64, dy: f64) {
        self.inner.nudge(dx, dy)
    }

    pub fn add_export_preset(&mut self, id: u32) {
        self.inner.add_export_preset(id)
    }

    pub fn remove_export_preset(&mut self, id: u32, index: usize) {
        self.inner.remove_export_preset(id, index)
    }

    pub fn set_export_preset(&mut self, id: u32, index: usize, scale: f64, format: &str) {
        self.inner.set_export_preset(id, index, scale, format)
    }

    pub fn undo(&mut self) {
        self.inner.undo()
    }

    pub fn redo(&mut self) {
        self.inner.redo()
    }
}
