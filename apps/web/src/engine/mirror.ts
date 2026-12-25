import type { Scene, SceneNode } from "../types";
import type { Engine } from "./pkg/ligma_core";

/** An id for a layer that is as it was, or a pair of the layer (its id, if
 * only its children changed) and its children. */
type Change = number | [number | SceneNode, Change[]];

/**
 * The engine's scene as React data. Only layers that changed are read, and
 * the others stay the same objects, so that a drag among thousands of layers
 * doesn't rebuild them all in every frame.
 */
export function readScene(engine: Engine, last: Scene | null): Scene {
  const changes = JSON.parse(engine.changes()) as Change[];
  const view = JSON.parse(engine.view()) as Omit<Scene, "nodes">;
  if (last && isSame(changes, last.nodes)) return { ...view, nodes: last.nodes };

  const known = new Map<number, SceneNode>();
  const learn = (nodes: SceneNode[]) => {
    for (const n of nodes) {
      known.set(n.id, n);
      if (n.children.length > 0) learn(n.children);
    }
  };
  if (last) learn(last.nodes);
  const apply = (list: Change[]): SceneNode[] =>
    list.map((c) => {
      if (typeof c === "number") return known.get(c)!;
      const layer = typeof c[0] === "number" ? known.get(c[0])! : c[0];
      return { ...layer, children: apply(c[1]) };
    });
  return { ...view, nodes: apply(changes) };
}

const isSame = (changes: Change[], nodes: SceneNode[]) =>
  changes.length === nodes.length && changes.every((c, i) => c === nodes[i].id);
