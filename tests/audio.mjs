// SPDX-License-Identifier: MPL-2.0
import test from "node:test";
import assert from "node:assert/strict";
import { timeline, voiceParts } from "../mobile/audio.js";

const id = "ab".repeat(16);
const sample = Buffer.alloc(450000, 91).toString("base64");
const pieces = voiceParts(id, 59000, "webm", sample, true);
const row = text => ({mine:false, text});
const noCall = () => assert.fail("unexpected signal");

test("online audio reconstructs out of order without mixing senders or repeats", () => {
  assert.equal(pieces.length, 30);
  assert.ok(pieces.every(piece => piece.length < 21000));
  const rows = timeline([...pieces.slice().reverse().map(row), row(pieces[0]),
    {mine:true, text:pieces[1]}, row("hi")], noCall);
  assert.equal(rows.length, 3);
  assert.equal(rows[0].parts.join(""), sample);
  assert.equal(rows[0].ms, 59000);
  assert.ok(rows[1].parts.includes(""));
  assert.equal(rows[2].text, "hi");
});

test("local and nearby notes are single messages", () => {
  const parts = voiceParts(id, 5000, "mp4", sample, false);
  assert.equal(parts.length, 1);
  assert.equal(timeline(parts.map(row), noCall)[0].parts.join(""), sample);
});

test("invalid formats and excessive counts are discarded, only incoming signals reach calls", () => {
  const seen = [];
  const signal = "~moon.call.1/abc";
  const rows = timeline([row(pieces[0].replace(":webm:", ":html:")),
    row(pieces[0].replace(":30:", ":99:")), row(signal), {mine:true,text:signal}], x => seen.push(x));
  assert.deepEqual(seen, [signal]);
  assert.equal(rows.length, 0);
});
