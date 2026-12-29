import assert from "node:assert/strict";
import { test } from "node:test";
import { boxes } from "../src/plan.ts";

const step = (name: string, more = {}) => ({ step: { name, ...more } });
const plan = {
  name: "order",
  nodes: [
    step("pay", { undo: "once", instead: { name: "invoice", kind: "tx" }, hold_on_refusal: true }),
    { all: { name: "send", lanes: [{ plan: { name: "mail", nodes: [step("thank")] }, optional: true }] } },
    { each: { name: "pack", lane: { plan: { name: "box", nodes: [step("fill")] } } } },
    { choose: { name: "how", arms: [{ name: "fast", nodes: [step("fly")] }] } },
    { later: { name: "new", speed: { name: "x", kind: "y" } } },
  ],
};

test("a definition is boxes in boxes", () => {
  const steps = (
    [
      ["pay", "completed"],
      ["pack/0/fill", "completed"],
      ["pack/1/fill", "unknown"],
      ["pack/12/fill", "completed"],
      ["how/fast/fly", "running"],
    ] as const
  ).map(([step, state]) => ({ step, state, reason: null }));
  const [pay, send, pack, how, later] = boxes(plan, steps);
  assert.deepEqual(pay, {
    kind: "step",
    name: "pay",
    at: "pay",
    notes: ["undo: once", "instead: invoice (tx)", "hold on refusal"],
    states: [{ state: "completed", count: 1 }],
  });
  const thank = { kind: "step", name: "thank", at: "send/mail/thank", notes: [], states: [] };
  assert.deepEqual(send, {
    kind: "all",
    name: "send",
    at: "send",
    notes: [],
    lanes: [{ name: "mail", at: "send/mail", notes: ["optional"], boxes: [thank] }],
  });
  assert.ok(pack && "lanes" in pack && how && "lanes" in how);
  assert.deepEqual(pack.lanes[0]?.boxes[0], {
    kind: "step",
    name: "fill",
    at: "pack/*/fill",
    notes: [],
    states: [
      { state: "completed", count: 2 },
      { state: "unknown", count: 1 },
    ],
  });
  assert.equal(how.lanes[0]?.boxes[0]?.at, "how/fast/fly");
  // A later version of the library may have more.
  assert.deepEqual(later, { kind: "later", name: "new", at: "new", notes: ["speed: x (y)"], lanes: [] });
});

test("something else is nothing", () => {
  assert.deepEqual(boxes(null), []);
  assert.deepEqual(boxes({ nodes: [3, null, { step: null }] }), [
    { kind: "step", name: "?", at: "?", notes: [], states: [] },
  ]);
});
