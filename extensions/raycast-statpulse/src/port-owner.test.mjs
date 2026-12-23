import assert from "node:assert/strict";
import { test } from "node:test";
import { stillListening } from "./port-owner.ts";

const node = { port: 3000, pid: 10 };
const other = { port: 3000, pid: 20 };

test("kills only while the port still belongs to the listed processes", () => {
  assert.equal(stillListening([node], [node], node), true);
  assert.equal(stillListening([node], [other], node), false);
  assert.equal(stillListening([node], [node, other], node), false);
  assert.equal(stillListening([node], [], node), false);
  assert.equal(stillListening([node, other], [node, other], node), true);
});
