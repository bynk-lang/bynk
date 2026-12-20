import { test } from "node:test";
import assert from "node:assert/strict";
import { __bynkSql, __bynkSqlLower } from "../src/sql.ts";

test("a statement lowers to ?1.. with the holes' values, in order", () => {
  const q = __bynkSql(
    ["SELECT a FROM t WHERE x = ", " AND y > ", " AND x < ", ""],
    [
      { kind: "int", value: 7 },
      { kind: "text", value: "k" },
      { kind: "int", value: 7 },
    ],
  );
  assert.deepEqual(__bynkSqlLower(q, "d1"), {
    sql: "SELECT a FROM t WHERE x = ?1 AND y > ?2 AND x < ?3",
    params: [
      { tag: "Integer", value: 7 },
      { tag: "Text", value: "k" },
      { tag: "Integer", value: 7 },
    ],
  });
});

test("a hole-free statement is its text", () => {
  assert.deepEqual(__bynkSqlLower(__bynkSql(["SELECT 1"], []), "d1"), { sql: "SELECT 1", params: [] });
});

test("each kind binds as its D1 value", () => {
  const holes = [
    { kind: "real", value: 1.5 },
    { kind: "bool", value: true },
    { kind: "decimal", value: { coefficient: 5n, scale: 1 } },
    { kind: "instant", value: 1000 },
    { kind: "bytes", value: new Uint8Array([1]) },
  ] as const;
  const lowered = __bynkSqlLower(__bynkSql(["", "", "", "", "", ""], holes), "d1");
  assert.deepEqual(
    lowered.params.map((p: { tag: string }) => p.tag),
    ["Real", "Boolean", "Numeric", "Timestamp", "Blob"],
  );
});

test("an Option hole binds Null for None and its value for Some", () => {
  const q = __bynkSql(
    ["", "", ""],
    [
      { kind: "text", value: { tag: "None" }, opt: true },
      { kind: "int", value: { tag: "Some", value: 3 }, opt: true },
    ],
  );
  assert.deepEqual(__bynkSqlLower(q, "d1").params, [{ tag: "Null" }, { tag: "Integer", value: 3 }]);
});

test("an explicit SqlValue passes through, and inside an Option too", () => {
  const q = __bynkSql(
    ["", "", ""],
    [
      { kind: "explicit", value: { tag: "Blob", value: new Uint8Array([2]) } },
      { kind: "explicit", value: { tag: "None" }, opt: true },
    ],
  );
  const params = __bynkSqlLower(q, "d1").params as unknown as { tag: string }[];
  assert.equal(params[0].tag, "Blob");
  assert.deepEqual(params[1], { tag: "Null" });
});

test("Analytics Engine's SQL numbers its holes $1.. and binds the same values", () => {
  const q = __bynkSql(
    ["SELECT count() FROM {dataset} WHERE blob1 = ", " AND double1 > ", ""],
    [
      { kind: "text", value: "k" },
      { kind: "int", value: 3 },
    ],
  );
  assert.deepEqual(__bynkSqlLower(q, "analytics"), {
    sql: "SELECT count() FROM {dataset} WHERE blob1 = $1 AND double1 > $2",
    params: [
      { tag: "Text", value: "k" },
      { tag: "Integer", value: 3 },
    ],
  });
});
