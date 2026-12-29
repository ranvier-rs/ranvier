// A definition as boxes in boxes, with how far the steps have come.

import type { Schemas } from "./api.svelte.ts";

type Phase = Schemas["StepState"];
type Written = Record<string, unknown>;

/** So many rounds of a step are in this state. It is one, but in the lanes of a list. */
export type Count = { state: Phase; count: number };

export type Step = { kind: "step"; name: string; at: string; notes: string[]; states: Count[] };
export type Group = { kind: string; name: string; at: string; notes: string[]; lanes: Lane[] };
export type Lane = { name: string; at: string; notes: string[]; boxes: Box[] };
export type Box = Step | Group;

export const isStep = (box: Box): box is Step => box.kind === "step";

const object = (it: unknown): Written =>
  typeof it === "object" && it !== null && !Array.isArray(it) ? (it as Written) : {};
const list = (it: unknown): unknown[] => (Array.isArray(it) ? it : []);
const name = (it: Written) => (typeof it.name === "string" ? it.name : "?");

/** What is said about it, also if this version of the page does not know it. */
function notes(of: Written, without: string[]): string[] {
  return Object.entries(of)
    .filter(([key]) => !without.includes(key))
    .map(([key, value]) => {
      const what = key.replaceAll("_", " ");
      if (value === true) return what;
      if (key === "kind") return String(value);
      if (typeof value !== "object" || value === null) return `${what}: ${value}`;
      const inner = object(value);
      const more = notes(inner, ["name"]);
      return `${what}: ${name(inner)}${more.length > 0 ? ` (${more.join(", ")})` : ""}`;
    });
}

/** The address of a step, where the number of a lane is `*`. */
const general = (at: string) => at.replace(/\/\d+\//g, "/*/");

/** `steps` is empty for a definition that nothing is done with. */
export function boxes(plan: unknown, steps: Schemas["Step"][] = []): Box[] {
  const states = new Map<string, Map<Phase, number>>();
  for (const { step, state } of steps) {
    // A lane can have the name `0`, too.
    for (const at of new Set([step, general(step)])) {
      const counts = states.get(at) ?? new Map<Phase, number>();
      states.set(at, counts.set(state, (counts.get(state) ?? 0) + 1));
    }
  }
  return nodes(plan, "", states);
}

function nodes(plan: unknown, before: string, states: Map<string, Map<Phase, number>>): Box[] {
  return list(object(plan).nodes).flatMap((node) =>
    Object.entries(object(node)).map(([kind, value]): Box => {
      const it = object(value);
      const at = before + name(it);
      if (kind === "step") {
        const counts = [...(states.get(at) ?? [])];
        return {
          kind,
          name: name(it),
          at,
          notes: notes(it, ["name"]),
          states: counts.map(([state, count]) => ({ state, count })),
        };
      }
      const lane = (title: string, inner: unknown, more: string[]): Lane => ({
        name: title,
        at: `${at}/${title}`,
        notes: more,
        boxes: nodes(inner, `${at}/${title}/`, states),
      });
      const laned = (one: unknown, title?: string) => {
        const inner = object(object(one).plan);
        return lane(title ?? name(inner), inner, notes(object(one), ["plan"]));
      };
      return {
        kind,
        name: name(it),
        at,
        notes: notes(it, ["name", "lanes", "lane", "arms"]),
        lanes: [
          ...list(it.lanes).map((one) => laned(one)),
          ...("lane" in it ? [laned(it.lane, "*")] : []),
          ...list(it.arms).map((arm) => lane(name(object(arm)), arm, [])),
        ],
      };
    }),
  );
}
