"use strict";

/**
 * Declaration checks for the typed per-query batch error (Qdrant 1.20.3).
 * Wrapper-only: reads index.d.ts, no native binding required.
 */

const { test } = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");

const dts = fs.readFileSync(path.join(__dirname, "index.d.ts"), "utf8");

function block(header) {
  const start = dts.indexOf(header);
  assert.notStrictEqual(start, -1, "missing declaration: " + header);
  const end = dts.indexOf("\n}", start);
  return dts.slice(start, end);
}

test("ExecResponse declares optional batch_error", () => {
  assert.match(block("export interface ExecResponse {"), /\n\s*batch_error\?: QueryBatchError \| null;/);
});

test("QueryBatchError declares code, message, and optional point_id", () => {
  const body = block("export interface QueryBatchError {");
  assert.match(body, /\n\s*code: QueryBatchErrorCode;/);
  assert.match(body, /\n\s*message: string;/);
  assert.match(body, /\n\s*point_id\?: number \| string \| bigint;/);
});

test("QueryBatchErrorCode is the snake_case wire union", () => {
  const start = dts.indexOf("export type QueryBatchErrorCode =");
  assert.notStrictEqual(start, -1);
  const decl = dts.slice(start, dts.indexOf(";", start));
  const codes = [...decl.matchAll(/"([a-z_]+)"/g)].map((m) => m[1]);
  assert.deepStrictEqual(codes, ["point_not_found", "not_found", "bad_request", "other"]);
});
