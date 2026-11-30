// Table-driven boundary cases of lyrics.pick.
import { test } from "node:test";
import assert from "node:assert/strict";
import { pick } from "../ui/lyrics.js";

const L = [{ t: 10, text: "a" }, { t: 20, text: "b" }, { t: 30, text: "c" }];

const cases = [
  { name: "before the first line",    lines: L,  pos: 5,  expect: { current: null, next: "a" } },
  { name: "between two lines",        lines: L,  pos: 15, expect: { current: "a",  next: "b" } },
  { name: "exactly on a line time",   lines: L,  pos: 20, expect: { current: "b",  next: "c" } },
  { name: "after the last line",      lines: L,  pos: 99, expect: { current: "c",  next: null } },
  { name: "empty lyrics",             lines: [], pos: 15, expect: { current: null, next: null } },
];

for (const c of cases) {
  test(c.name, () => assert.deepEqual(pick(c.lines, c.pos), c.expect));
}
