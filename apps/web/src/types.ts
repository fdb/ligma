export type NodeKind =
  | "frame"
  | "group"
  | "rect"
  | "ellipse"
  | "text"
  | "image"
  | "path"
  | "component"
  | "instance"
  | "bool";

export type Tool = "select" | "frame" | "rect" | "ellipse" | "text" | "pen" | "hand";

/** A bezier anchor (path nodes). Absolute world coordinates; handles
 * coinciding with the point mean a corner. */
export interface PathAnchor {
  x: number;
  y: number;
  hxIn: number;
  hyIn: number;
  hxOut: number;
  hyOut: number;
}

export interface GradientStop {
  position: number;
  color: string;
  /** Left out when opaque. */
  opacity?: number;
}

export interface Paint {
  color: string;
  opacity: number;
  /** "solid", "linear" or "radial". */
  kind: string;
  stops: GradientStop[];
  /** Gradient direction in degrees; 0 → right, 90 → down. */
  angle: number;
  /** Exact gradient placement, taking precedence over `angle`. */
  transform?: number[];
}

export interface Shadow {
  /** Falls inside the layer's edge. */
  inner: boolean;
  x: number;
  y: number;
  blur: number;
  spread: number;
  color: string;
  opacity: number;
}

/** A styled run of a text. Offsets count characters. */
export interface Span {
  start: number;
  len: number;
  bold: boolean;
  italic: boolean;
  color: string;
  /** Font size override; 0 = the node's own size. */
  size: number;
  /** Font family override; "" = the node's own family. */
  family: string;
  /** Font weight override; left out or 0 = the node's own, or bold. */
  weight?: number;
}

/** A size to start a frame with. */
export interface FrameSize {
  group: string;
  name: string;
  w: number;
  h: number;
}

export type ExportFormat = "png" | "jpg" | "svg" | "pdf";

export interface ExportPreset {
  scale: number;
  format: ExportFormat;
}

export interface SceneNode {
  id: number;
  /** Identifies the layer across copies of the file; `id` is only a handle. */
  uid: string;
  name: string;
  kind: NodeKind;
  x: number;
  y: number;
  w: number;
  h: number;
  /** Degrees clockwise about the node's center (0 for groups/bools/paths). */
  rotation: number;
  visible: boolean;
  locked: boolean;
  fills: Paint[];
  strokes: Paint[];
  strokeWeight: number;
  strokeCap: "butt" | "round" | "square";
  strokeJoin: "miter" | "round" | "bevel";
  miterLimit: number;
  /** Alternating dash and gap lengths; empty = solid. */
  dashes: number[];
  dashOffset: number;
  opacity: number;
  blendMode: string;
  cornerRadius: number;
  /** Clockwise from the top left, if they aren't all the same. The engine
   * leaves this and the other optional properties out at their defaults. */
  cornerRadii?: [number, number, number, number];
  shadows?: Shadow[];
  blur?: number;
  text: string;
  fontSize: number;
  fontFamily: string;
  /** 400 when left out. */
  fontWeight?: number;
  /** A multiple of the font size; 1.4 when left out. */
  lineHeight?: number;
  /** A multiple of the font size. */
  letterSpacing?: number;
  /** How the box follows the text; "fixed" when left out. */
  textFit?: "fixed" | "height" | "width";
  textAlign: "left" | "center" | "right";
  textValign: "top" | "middle" | "bottom";
  image: string;
  points: PathAnchor[];
  closed: boolean;
  /** Extra contours, filled together with `points` under `fillRule`. */
  inner: PathAnchor[][];
  /** Indices into `inner` of the contours that aren't closed. */
  openInner: number[];
  fillRule: "nonzero" | "evenodd";
  spans: Span[];
  /** Master component id (instance nodes only). */
  component: number;
  /** Boolean operation (bool nodes only): "union" | "subtract" | "intersect". */
  boolOp: string;
  exportPresets: ExportPreset[];
  children: SceneNode[];
}

export interface Scene {
  nodes: SceneNode[];
  selection: number[];
  hovered: number | null;
  tool: Tool;
  zoom: number;
  panX: number;
  panY: number;
  /** Id of the path in vector-edit mode, or null. */
  pathEdit: number | null;
  generation: number;
  docGeneration: number;
}

/** Something changed on two sides that couldn't be combined. */
export interface Conflict {
  /** The layer, or 0 if it no longer exists. */
  id: number;
  name: string;
  what: string;
  mine: string;
  theirs: string;
  /** Whether the document has our side now, rather than theirs. */
  keptMine: boolean;
}

export function findNode(nodes: SceneNode[], id: number): SceneNode | null {
  for (const n of nodes) {
    if (n.id === id) return n;
    const found = findNode(n.children, id);
    if (found) return found;
  }
  return null;
}
