// node --test server/test.mjs

import assert from "node:assert/strict";
import { test } from "node:test";
import { CLAIMABLE_AFTER, handle, memoryStore, MAX_LOOKUP } from "./registry.mjs";

const A = "a".repeat(64);
const B = "b".repeat(64);
const C = "c".repeat(64);
// Two RustCords' secrets.
const MINE = "1".repeat(64);
const THEIRS = "2".repeat(64);
const post = (path, body, type = "application/json") =>
  new Request(`http://x${path}`, { method: "POST", headers: type ? { "content-type": type } : {}, body: typeof body === "string" ? body : JSON.stringify(body) });
const get = (path) => new Request(`http://x${path}`);
const call = async (store, now, path, body) => (await handle(post(path, body), store, now)).json();

test("the first hello sets the join date; later ones only move last-seen", async () => {
  const store = memoryStore();
  assert.deepEqual(await call(store, 1000, "/v1/hello", { key: A }), { now: 1000, users: { [A]: [1000, 1000] } });
  assert.deepEqual(await call(store, 1300, "/v1/hello", { key: A }), { now: 1300, users: { [A]: [1000, 1300] } });
});

test("hello answers only about yourself; lookup only about who you asked", async () => {
  const store = memoryStore();
  await call(store, 1000, "/v1/hello", { key: A });
  assert.deepEqual(await call(store, 1400, "/v1/hello", { key: B }), { now: 1400, users: { [B]: [1400, 1400] } });
  assert.deepEqual(await call(store, 1500, "/v1/lookup", { keys: [A, C, A] }), { now: 1500, users: { [A]: [1000, 1000] } });
  assert.deepEqual(await call(store, 1500, "/v1/lookup", { keys: [] }), { now: 1500, users: {} });
});

test("bye hides the row; its owner's hello brings it back with the same join date", async () => {
  const store = memoryStore();
  await call(store, 1000, "/v1/hello", { key: A, secret: MINE });
  assert.deepEqual(await call(store, 2000, "/v1/bye", { key: A, secret: MINE }), { now: 2000, users: {} });
  assert.deepEqual((await call(store, 2100, "/v1/lookup", { keys: [A] })).users, {});
  assert.deepEqual((await call(store, 3000, "/v1/hello", { key: A, secret: MINE })).users[A], [1000, 3000]);
});

test("a row belongs to the first secret: no other can say hello for it or hide it", async () => {
  const store = memoryStore();
  await call(store, 1000, "/v1/hello", { key: A, secret: MINE });
  for (const [path, body] of [
    ["/v1/hello", { key: A, secret: THEIRS }],
    ["/v1/bye", { key: A, secret: THEIRS }],
    ["/v1/hello", { key: A }],
    ["/v1/bye", { key: A }],
  ]) {
    assert.equal((await handle(post(path, body), store, 1500)).status, 403, `${path} ${JSON.stringify(body)}`);
  }
  assert.deepEqual((await call(store, 1600, "/v1/lookup", { keys: [A] })).users, { [A]: [1000, 1000] });
  // Only a hash of the secret is kept.
  assert.ok(!JSON.stringify([...store.rows.values()]).includes(MINE));
});

test("a hidden row can't be found out or brought back by anyone else", async () => {
  const store = memoryStore();
  await call(store, 1000, "/v1/hello", { key: A, secret: MINE });
  await call(store, 2000, "/v1/bye", { key: A, secret: MINE });
  // Someone else's bye answers as it would for a key with no row.
  assert.deepEqual(await call(store, 2100, "/v1/bye", { key: A, secret: THEIRS }), await call(store, 2100, "/v1/bye", { key: C, secret: THEIRS }));
  // Their hello makes a new row, as for anyone without one: the old date isn't shown.
  assert.deepEqual((await call(store, 2200, "/v1/hello", { key: A, secret: THEIRS })).users[A], [2200, 2200]);
  // Rows from before owners existed, hidden, start over the same way.
  const old = memoryStore(new Map([[B, { joined: 500, seen: 600, hidden: true, owner: null }]]));
  assert.deepEqual((await call(old, 2300, "/v1/hello", { key: B, secret: THEIRS })).users[B], [2300, 2300]);
});

test("rows from before owners existed are claimed by the first secret", async () => {
  const store = memoryStore(new Map([[A, { joined: 500, seen: 600, hidden: false, owner: null }]]));
  // RustCords without a secret still reach a row nobody has claimed.
  assert.deepEqual((await call(store, 700, "/v1/hello", { key: A })).users[A], [500, 700]);
  assert.deepEqual((await call(store, 800, "/v1/hello", { key: A, secret: MINE })).users[A], [500, 800]);
  assert.equal((await handle(post("/v1/hello", { key: A }), store, 900)).status, 403);
  assert.equal((await handle(post("/v1/hello", { key: A, secret: THEIRS }), store, 900)).status, 403);
  // A bye claims it too, so turning the badge back on keeps its date.
  const hidden = memoryStore(new Map([[B, { joined: 500, seen: 600, hidden: false, owner: null }]]));
  await call(hidden, 700, "/v1/bye", { key: B, secret: MINE });
  assert.deepEqual((await call(hidden, 800, "/v1/hello", { key: B, secret: MINE })).users[B], [500, 800]);
});

test("a row nobody said hello for in 30 days can be claimed by another secret", async () => {
  const store = memoryStore();
  await call(store, 1000, "/v1/hello", { key: A, secret: MINE });
  assert.equal((await handle(post("/v1/hello", { key: A, secret: THEIRS }), store, 1000 + CLAIMABLE_AFTER)).status, 403);
  const later = 1001 + CLAIMABLE_AFTER;
  assert.equal((await handle(post("/v1/hello", { key: A }), store, later)).status, 403);
  assert.deepEqual((await call(store, later, "/v1/hello", { key: A, secret: THEIRS })).users[A], [1000, later]);
  assert.equal((await handle(post("/v1/hello", { key: A, secret: MINE }), store, later + 1)).status, 403);
});

test("the rows can't be listed, and only hashed keys are accepted", async () => {
  const store = memoryStore();
  await call(store, 1000, "/v1/hello", { key: A });
  for (const path of ["/v1/users", "/v1/lookup", "/v1/hello", "/"]) {
    assert.equal((await handle(get(path), store)).status, 404, path);
  }
  for (const body of [{ key: "123456789012345678" }, { key: A.toUpperCase() }, { key: A + "a" }, {}, "nope", { key: B, secret: "short" }, { key: B, secret: 1 }, { key: B, secret: null }]) {
    assert.ok((await handle(post("/v1/hello", body), store, 1000)).status >= 400, JSON.stringify(body));
  }
  const tooMany = Array.from({ length: MAX_LOOKUP + 1 }, (_, i) => i.toString(16).padStart(64, "0"));
  for (const body of [{ keys: "x" }, { keys: [A, "123"] }, { keys: tooMany }, {}]) {
    assert.ok((await handle(post("/v1/lookup", body), store, 1000)).status >= 400, JSON.stringify(body).slice(0, 60));
  }
  assert.equal(store.rows.size, 1);
});

test("only JSON requests are read, so a web page can't write rows through a browser", async () => {
  const store = memoryStore();
  for (const type of [null, "text/plain", "text/plain;charset=UTF-8", "application/x-www-form-urlencoded"]) {
    assert.equal((await handle(post("/v1/hello", { key: A }, type), store, 1000)).status, 415, String(type));
  }
  assert.equal(store.rows.size, 0);
  assert.equal((await handle(post("/v1/hello", { key: A }, "Application/JSON; charset=utf-8"), store, 1000)).status, 200);
  assert.equal(store.rows.size, 1);
});
