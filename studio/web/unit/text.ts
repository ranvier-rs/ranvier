import assert from "node:assert/strict";
import { test } from "node:test";
import { away, command, quoted, shown, words } from "../src/text.ts";

test("what deceives is written out", () => {
  assert.equal(shown("a\u202eb"), "a\\u{202e}b");
  assert.equal(shown("a\u001b[2Jb\n"), "a\\u{1b}[2Jb\\u{a}");
  assert.equal(shown("one\ntwo", true), "one\ntwo");
  assert.equal(shown("김, kim 🙂"), "김, kim 🙂");
  assert.equal(words("did_not_happen"), "did not happen");
});

test("a command can be pasted", () => {
  assert.equal(quoted("it's"), `'it'\\''s'`);
  assert.equal(quoted(""), "''");
  assert.equal(
    command("approve", "https://shop.example.com/", "r 1; rm", 4),
    "ranvier ops approve 'r 1; rm' --url https://shop.example.com/ --revision 4",
  );
  assert.equal(
    command("reject", "http://localhost:9090/", "-r", 4),
    "ranvier ops reject --url http://localhost:9090/ --revision 4 -- -r",
  );
});

test("how long ago", () => {
  const now = Date.parse("2027-01-02T00:00:00Z");
  assert.equal(away("2027-01-01T23:59:18Z", now), "42 s ago");
  assert.equal(away("2027-01-01T21:01:00Z", now), "2 h ago");
  assert.equal(away("2027-01-05T00:00:00Z", now), "in 3 d");
  assert.equal(away("2027-01-02T00:00:00Z", now), "now");
});
