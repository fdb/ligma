# TODO / FEATURE WISHLIST

- work more on refining the design: tighten up in some spaces, where you can, make the UI feel nice and usable

- SVG import, what is still reported as left out: clips that aren't a rectangle or circle, masks, filters, patterns, arrowheads (markers), text on a path
- Opening a file without a connection: the web editor keeps working when the connection drops, but a page that isn't open yet can't load. The desktop app does this
- Desktop: a file that another app changes, moves or renames while it is open isn't noticed yet; local files aren't saved by themselves and have no version history; no dark mode
- Desktop cloud files: others' changes arrive within 10 seconds, not instantly (the web uses a WebSocket); version history and sharing open in the browser
- PDF import, what is still approximated: clips that aren't a rectangle or circle (need masks), knockout groups, tiling patterns, mesh gradients on shapes other than boxes, and the weight of fonts embedded from a variable font, which PDFs don't record
- Paste from the web app's Edit menu only knows copied layers; ⌘V also takes pictures, SVG and text from other apps
- The desktop canvas draws elliptical gradients as circles and gradient strokes in one color (its exports are exact)
- Group opacity and blend modes apply to each child separately instead of to the group as a whole

- Desktop and web: resizing snaps to edges, not yet to equal gaps
- Web: opacity typed as two digits is two undo steps (one on the desktop)

# DONE (things are moved here once they are done)

- A real Mac app: a window for each document, menus that follow the selection, Open Recent (also in the Dock), the system's own question about unsaved changes, printing, Show in Finder, Finder icons and Quick Look with the drawing itself, a new icon, and windows that reopen where they were
- Cloud files on the desktop: optional Google sign-in (session in the keychain), a list of your own and shared files, autosave, opening and editing without a connection, merging with a conflict list, view-only files

- Editing several layers at once, in both apps: the panel shows "Mixed" where layers differ, and an edit reaches all of them as one undo step
- Typography: font weights 100 to 900, line height, letter spacing, and text boxes as wide or as high as their text (doc v5→v6). A click with the text tool starts writing, and a text layer is called after what it says until it is renamed. The web text editor has its own undo and treats emoji as whole characters
- Shadows (drop and inner), layer blur and a radius per corner, on canvas and in PNG, SVG and PDF
- Frame sizes to start from (phones, tablets, paper, social) while the frame tool is chosen; duplicating a frame puts the copy beside it, and duplicating a moved copy repeats the distance
- Shortcuts: digits for opacity, Tab and Shift+Tab between layers, Enter and Shift+Enter in and out of containers, ⌘] and ⌘[ by one step, copy and paste style, paste in place, Shift+H and Shift+V to flip, zoom to selection, Escape to leave a drag, Alt to measure distances
- Large documents: React gets only the layers that changed, the web layers list draws only the rows in sight, the web canvas is drawn only when something changes, and edits of many layers no longer look each one up from the top. `cargo test -p ligma-editor --release --test speed -- --ignored --nocapture` prints times

- PNG and JPEG: layers export as JPG next to PNG (transparent parts turn white, quality 92, doc v6→v7), Edit > Copy as PNG copies at 2x, and the web exports several selected layers at once. Pictures, SVG and text paste on the web, and layers paste between tabs. Several files can be placed or dropped at once. The web makes photos fit the 8 MB upload limit and converts types the browser can read but the server doesn't store (AVIF, BMP, and HEIC in Safari). The desktop keeps the colors of photos in wide color spaces such as Display P3, and File > Open also takes pictures, SVG, PDF and Illustrator files, as a new document
- PDF export: any layer or selection from the Export panel, or File > Export Frames to PDF… for one page per frame. Shapes stay vector, text stays selectable text with its fonts embedded, pictures keep their quality, and anything that had to change is named in a notice. The web downloads the PDF writer (`ligma-formats-web`) the first time it is used
- Offline edits merge: per layer and per property, text word by word, undo only takes back your own changes; real conflicts are listed with "Keep mine" / "Keep theirs" and never block; unsaved work survives closing the tab; File > Version history (doc v4→v5, unique layer ids)
- Choosing pages: a PDF of several pages asks which ones to open, with a preview of each page. Type "1-10, 12", click a page, Shift-click a range, or take all of them (up to 200 at a time). Works for new documents and for files placed in one, on web and desktop. The web's file list has "Open a file" for PDF, Illustrator, SVG and pictures, which can also be dropped there
- PDF and Illustrator import: File > Import SVG, PDF or Illustrator… (desktop: Place Image, SVG or PDF…) or drop a file. Each page becomes a frame; shapes, gradients, pictures, clips, blend modes and named layers come over, and glyphs are put back together into lines and paragraphs of editable text in the original font, weight and letter spacing. Illustrator files work when saved with “Create PDF Compatible File”, its default. What had to change and which fonts are missing is named in a notice. The file is read in a worker on the web and a thread on the desktop, so a hostile one can't take the editor down
- SVG import: File > Import SVG, PDF or Illustrator… or drop a file on the canvas; shapes, paths, text, gradients, CSS styles, symbols and embedded bitmaps become editable layers in one undo step, and anything Ligma can't hold is named in a notice. Artwork arrives as a group so it scales with its contents, or as a frame when the page cuts something off
- Stroke ends, corners and dashes, the non-zero fill rule, gradient placement and per-stop opacity (doc v3→v4); SVG export writes all of them, and embeds bitmaps; SVG and PNG exports leave room for strokes

- Path tool niceties + general rotation (see HANDOFF.md): pen anchors snap to the in-progress path's x/y lines with red guides (Ctrl/Cmd bypasses snapping everywhere — pen, anchor drags, moves, resize); vector edit gained a segment-hover highlight with a midpoint insert dot (true de Casteljau split), segment-body drag (moves both endpoints), and a transform box around a multi-anchor selection (corner scales, outer ring rotates; Shift = proportional / 15°); general rotation via a new `rotation` Node field (doc v2→v3) with rotate rings outside every selection's corners and a `∠` panel field — rendering/hit-testing/snapping/bounds/labels/zoom-fit/booleans/SVG all follow the rotated geometry while stored coordinates stay world-true (rotation cascades to children and bakes into path anchors); double-clicking a rect/ellipse converts it to an editable path

- Frame/group children show parent-relative X/Y in the panel (typing 0,0 puts a child at its frame's top-left); geometry stays absolute internally and SVG export was already frame-relative
- Drawing a shape inside a frame parents it at pointer-down, so the outliner shows it inside the frame from the first drag frame instead of snapping it in at release
- A non-empty frame's body is click-transparent: hovering or clicking inside selects nothing (children, the label, the outliner, or an empty frame select instead); a frame that's already selected still drags by its body, and the interior rubber band still scopes to the frame's children

- Live styled text editing: the inline editor is now a controlled contenteditable that shows bold/italic/color/size/family while you type — the toolbar styles the live selection, edits splice a local per-char style model (the browser never mutates the DOM itself), and closing the editor commits text + spans to the engine as one undo step

- Rich text, part 3 — per-span font size and family: the floating text toolbar gained a size field and a font dropdown that style the current selection; the engine lays out mixed-metric lines for real (wrap measures every run in its own font, each line's height follows its tallest run, runs share a baseline), spans export as SVG tspans with font-size/font-family, span fonts load from Google Fonts on open, and plain text keeps its exact old layout

- Outline stroke on open paths: an open pen path's stroke converts to a capsule-union outline — round joins at every bend and round caps at both ends (closed outlines keep their mitered rings)

- Pathfinder on 3+ shapes and on shapes with holes: the clipper now operates on whole even-odd regions (every contour of every operand, including path holes and nested boolean results), so Union/Subtract/Intersect accept any 2+ selection and fold bottom-to-top; coincident snapped edges are handled via a sub-visible tie-breaking nudge with the output snapped back to a 0.001px grid

- Code architecture: lib.rs (4.8k lines) split into focused modules — model (node/paint types + serde), tree (lookup/transform helpers), geometry (beziers, contours, bool results), clip (Greiner-Hormann + offsetting), text (span helpers), render (canvas), svg (export); lib.rs keeps the Engine itself (~3.2k)

- Non-destructive booleans: Union/Subtract/Intersect now produce a boolean group with the source shapes alive inside — move or edit a source (deep select / outliner) and the combined outline re-renders live; the group itself carries the fill/stroke, hit-tests against the computed result (holes miss), exports as an even-odd SVG path, ungroups back to the sources, and ⌘E flattens it into a real editable path
- Clicking one node of a multi-selection narrows the selection to it on release (Figma behavior)

- Frame-interior drags: dragging inside an empty frame moves the frame; inside a non-empty one it rubber-bands that frame's children (a plain click still selects the frame, and a selected frame still drags normally)
- Document colors in the color picker: a swatch row of the colors already used in the file (fills, strokes, gradient stops, text spans), most frequent first

- Deep select: double-clicking an item in a group selects that item (one container level per double-click, Figma-style); the deep-selected child can be resized, moved, and panel-edited directly, and double-clicking a grouped text/path once more opens its editor

- Shift constrains drags: squares/circles while drawing, original proportions while resizing from a corner
- The sides of the selection box are grab bands — drag any edge to resize that axis alone (with ns/ew cursors); corners keep working as before
- Resize drags snap the moving edge to nearby edges/centers — most usefully the parent frame's — with the same red guide lines as move snapping

- BUG fix: resizing a frame or group through the panel's W/H fields now scales its contents proportionally about the top-left (handle drags already did); groups gained W/H fields in the panel
- BUG fix: typing in a text item no longer overlaps the previous text — the canvas stops drawing a node while its inline editor is open, even when the node is nested in a frame or group

- Components & instances: ⌥⌘K turns the selection into a component (a frame-like master); "Create instance" places a live instance beside it that renders the master by reference — master edits show up in every instance immediately, instances resize by scaling the mapping, SVG export embeds the transformed master, and a deleted master leaves a placeholder

- Gradient handle on the canvas: selecting a node with a linear gradient shows a spoke from its center; dragging the dot re-aims the gradient live, coalescing into one undo step

- Rich text, part 2 — span colors + floating text toolbar: while editing, a toolbar hovers above the text with B/I buttons and color dots that style the current selection (buttons keep the textarea's selection alive); colored runs render on canvas, export as tspan fills, and clear via the white dot

- Radial gradient fills: the fill-type toggle cycles solid → linear → radial (center-out across the node, matching SVG paint server on export)
- Linear gradient fills: toggle any fill between solid and a linear gradient (stop hex inputs + angle in the panel, gradient preview in the swatch); rendered across the node's bounding box on canvas and as an SVG paint server, persisted with the document; picking a flat color reverts to solid

- Frame clipping: children render clipped to their frame's (rounded) bounds, on canvas and in SVG export; clipped-away overhang was already unreachable by clicks

- Rich text, part 1 — bold/italic spans: select text while editing and press ⌘B/⌘I (or use the B/I buttons in the Text panel for the whole node); style runs merge and split cleanly, render with real font variants on canvas, export as SVG tspans, persist with the document, and clamp when the text changes

- Outline stroke (right-click or Object menu): converts a shape's stroke into a filled even-odd ring path (mitered offsets of the closed outline, bevels at spikes); a filled body stays underneath, a stroke-only shape is replaced

- Pathfinder: Union / Subtract / Intersect on two selected shapes (right-click or Object menu) — Greiner-Hormann clipping on the flattened outlines, subject = the lower shape in z; results are multi-contour even-odd paths, so punched holes and split pieces both work, and they stay editable with the path tools

- Flatten (⌘E, also in the right-click and Object menus): merges the selected shapes into one multi-contour path filled under the even-odd rule, so overlaps become holes; rounded rects and ellipses convert to proper bezier arcs
- Frame selection (⌥⌘G): wraps the selection in a new frame sized to its bounding box

- Design polish round: selecting a nested layer auto-expands its ancestors in the outliner (Figma-style reveal); selects (blend, font, export) restyled to match the input chrome with a custom caret; tooltips on the terse X/Y/W/H/O/R/S field labels

- Path editing: dragged anchors snap to the stationary anchors' x/y axes, and control handles snap to anchor axes (easy vertical/horizontal tangents), with the same red guide lines as object snapping

- Bezier path tool, part 2 — node editing: double-click a path to edit; drag anchors (with marquee multi-select and shift-toggle), drag control handles (smooth points keep the mirror handle collinear at its own length, alt breaks the pair), double-click an anchor to toggle corner ↔ smooth, Delete removes selected anchors (the path dissolves under two), Escape exits

- Bezier path tool, part 1 — pen drawing (P): click places corner anchors, click-drag pulls out symmetric handles (smooth anchors), clicking the first anchor closes the path (closed paths get a fill), Enter/Escape/tool-switch commits an open path; paths render with beziers on canvas and in SVG export, hit-test against the actual outline, and move/resize/undo like any node

- Session chat: a floating chat bubble in the editor; messages broadcast live to everyone in the file through the presence room (ephemeral — nothing stored), with an unread badge

- Comments: press C (or the bubble in the toolbar) and click anywhere to pin a comment; pins carry the author's presence color/initial, open to read, and resolve away — synced live to every editor in the file

- Text: font picker with a curated Google Fonts set (stylesheets load lazily; opening a document fetches the fonts it uses)

- Outliner drag-reorganization: drag layer rows to reorder; drop onto a frame/group row to nest inside it (drop zones: above / into / below, with indicators)

- Text: word wrapping to the text box (greedy, against real canvas metrics) with explicit newlines; Enter inserts a newline while editing, Escape commits
- Text: horizontal (left/center/right) and vertical (top/middle/bottom) alignment, honored on canvas, in the inline editor, and in SVG export

- Image uploads: drop a file on the canvas or File > Place image. Assets are content-addressed in R2 (re-uploads dedupe); image nodes move/resize/blend like any layer and export to SVG/PNG

- Multiplayer presence: live named cursors over WebSockets (one presence room per document, hosted by its Durable Object), plus live document sync — when another editor saves, your copy refreshes automatically (unless you have unsaved changes; then last writer wins)
- Blend modes (multiply, screen, overlay, … — all 16 CSS modes) per layer, in canvas rendering and SVG export

- Custom color picker (SV square, hue + opacity sliders, hex input) with an eyedropper that samples pixels already on the canvas; picker drags coalesce into one undo step

- Text: text bug: text shifts around when clicking it to edit on the canvas
- If I draw an object in a frame, it appears in the outliner as belonging to that frame (and stays selectable inside it)
- Cmd-+ Cmd-- to zoom in / zoom out
- If I have multiple shapes I can transform them together (resize handles on the joint bounding box; also resizes groups)
- Right click menu: copy, cut, paste, duplicate, bring to front, send to back, group/ungroup, show/hide, lock/unlock, delete (+ ⌘C/⌘X/⌘V/⌘]/⌘[ shortcuts)

- Option-dragging to copy shapes
- Snapping to other shapes (edges + centers, red guide lines while dragging)
- Renaming a frame by clicking the name on the canvas (double-click the label)
- Editing text on the canvas by double-clicking and just typing
- "Copy as SVG" feature (Edit menu)
- Ligma menu that has all features of the app sorted like a classical Mac app (File/Edit/View/Object)
- Arrange options to align multiple objects or distribute them horizontally/vertically
- Change filename (click the name in the top bar)
- See file name in HTML title attribute and see it change when file name is changed in the doc
