import test from "node:test";
import assert from "node:assert/strict";
import { createClipboardSession } from "../src/clipboardSession.ts";

function setup() {
  const events = [];
  const pending = [];
  const sync = createClipboardSession((enabled, revision) => {
    events.push({enabled, revision});
    if (!enabled) return Promise.resolve(false);
    return new Promise(resolve => pending.push(resolve));
  });
  return { events, pending, sync };
}

test("waits for video hello, ignores duplicate hello, and stops on disconnect", async t => {
  t.mock.timers.enable({apis: ["setTimeout"]});
  const { events, pending, sync } = setup();
  sync.enable(false);
  sync.enable(true);
  assert.equal(events.length, 0);
  sync.stream(true);
  sync.stream(true);
  assert.equal(events.length, 1);
  sync.stream(false);
  pending.shift()(true);
  await Promise.resolve();
  t.mock.timers.tick(60_000);
  assert.deepEqual(events.map(e => e.enabled), [true, false]);
});

test("retries past the former five attempts and after host toggles sharing", async t => {
  t.mock.timers.enable({apis: ["setTimeout"]});
  const { events, pending, sync } = setup();
  sync.stream(true);
  for (let i = 0; i < 7; ++i) {
    pending.shift()(true);
    await Promise.resolve();
    t.mock.timers.tick(10_000);
  }
  assert.equal(events.length, 8);
  pending.shift()(true);
  await Promise.resolve();
  sync.enable(false);
  t.mock.timers.tick(60_000);
  assert.equal(events.length, 9);
  sync.enable(true);
  assert.equal(events.length, 10);
  assert.equal(events.at(-1).enabled, true);
  assert.ok(events.every((e, i) => i === 0 || e.revision > events[i - 1].revision));
});

test("an old attempt cannot restart a disabled or replaced session", async t => {
  t.mock.timers.enable({apis: ["setTimeout"]});
  const { events, pending, sync } = setup();
  sync.stream(true);
  sync.enable(false);
  sync.enable(true);
  pending.shift()(true);
  pending.shift()(false);
  await Promise.resolve();
  t.mock.timers.tick(60_000);
  assert.deepEqual(events.map(e => e.enabled), [true, false, true]);
});

test("the local opt-out survives late hello messages and video reconnection", () => {
  const { events, sync } = setup();
  sync.enable(false);
  sync.stream(true);
  sync.stream(false);
  sync.stream(true);
  assert.equal(events.length, 0);
  sync.enable(true);
  sync.enable(false);
  sync.stream(true);
  assert.deepEqual(events.map(e => e.enabled), [true, false]);
});

test("host consent gates retries, starts immediately on grant, and respects local opt-out", async t => {
  t.mock.timers.enable({apis: ["setTimeout"]});
  const { events, pending, sync } = setup();
  sync.stream(true, false);
  sync.stream(true); // quality changes may send another hello without the field
  assert.equal(events.length, 0);
  sync.host(true);
  assert.equal(events.length, 1);
  pending.shift()(true);
  await Promise.resolve();
  sync.host(false);
  t.mock.timers.tick(60_000);
  assert.deepEqual(events.map(e => e.enabled), [true, false]);
  sync.host(true);
  assert.equal(events.at(-1).enabled, true);
  sync.enable(false);
  sync.host(false);
  sync.host(true);
  assert.deepEqual(events.map(e => e.enabled), [true, false, true, false]);
  sync.stream(false);
  sync.host(true);
  assert.equal(events.length, 4);
});
