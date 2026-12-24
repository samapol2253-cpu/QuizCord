// Tests for login-handoff.js: it runs in a VM with a browser-like
// XMLHttpRequest, WebSocket and IPC, and the relay of the page's API requests,
// the held login and the gateway stand-in are checked there.
// Run with `node apps/rustcord/src/login-handoff.test.mjs` (CI does).
import fs from "node:fs";
import vm from "node:vm";
import assert from "node:assert/strict";
import { webcrypto } from "node:crypto";

const source = fs.readFileSync(new URL("login-handoff.js", import.meta.url), "utf8")
  .replace("__RUSTCORD_LOGIN_CAPABILITY__", "CAP:")
  .replace("__RUSTCORD_ANSWER__", "__answer")
  .replace("__RUSTCORD_MAX_REQUEST__", "262144");

class ProgressEventShim extends Event {
  constructor(type, init = {}) { super(type); this.loaded = init.loaded || 0; this.total = init.total || 0; this.lengthComputable = !!init.lengthComputable; }
}
class CloseEventShim extends Event {
  constructor(type, init = {}) { super(type); this.code = init.code; this.reason = init.reason; this.wasClean = init.wasClean; }
}

function makePage() {
  const posted = [];
  const browserSends = [];
  // A browser's XMLHttpRequest, as far as the script uses it.
  class FakeXHR extends EventTarget {
    #state = 0; #url = null; #sent = false;
    constructor() { super(); this.responseType = ""; this.timeout = 0; this.onreadystatechange = null; this.onload = null; this.onloadend = null; this.onerror = null; this.onabort = null; }
    get readyState() { return this.#state; }
    get status() { return 0; }
    get statusText() { return ""; }
    get responseText() { return ""; }
    get response() { return ""; }
    get responseURL() { return ""; }
    get responseXML() { return null; }
    getResponseHeader() { return null; }
    getAllResponseHeaders() { return ""; }
    open(method, url) { this.#state = 1; this.#url = url; this.#sent = false; this.dispatchEvent(new Event("readystatechange")); }
    setRequestHeader() { if (this.#state !== 1 || this.#sent) throw new DOMException("not opened", "InvalidStateError"); }
    send() { if (this.#state !== 1 || this.#sent) throw new DOMException("not opened", "InvalidStateError"); this.#sent = true; browserSends.push(this.#url); }
    abort() {}
    dispatchEvent(e) { const r = super.dispatchEvent(e); const h = this["on" + e.type]; if (typeof h === "function") h.call(this, e); return r; }
  }
  const realSockets = [];
  class FakeWebSocket extends EventTarget {
    constructor(url) { super(); realSockets.push(url); }
    get readyState() { return 0; }
  }
  FakeWebSocket.prototype.CONNECTING = 0; FakeWebSocket.prototype.OPEN = 1;
  const store = () => { const m = new Map(); return { getItem: k => (m.has(k) ? m.get(k) : null), setItem: (k, v) => m.set(k, String(v)), clear: () => m.clear() }; };
  const sandbox = {
    location: { origin: "https://discord.com", href: "https://discord.com/login#x", pathname: "/login" },
    sessionStorage: store(), localStorage: store(),
    performance, crypto: webcrypto, TextEncoder, TextDecoder, URL, Headers, Request, Response, Blob, FormData, URLSearchParams,
    atob, btoa, setTimeout, clearTimeout, Promise, Event, EventTarget, DOMException, Intl, JSON, Object, Array, Map, Set, WeakMap, Proxy, Reflect, String, Math, Uint8Array,
    ProgressEvent: ProgressEventShim, CloseEvent: CloseEventShim,
    navigator: { languages: ["en-US"], userAgent: "Mozilla/5.0 Chrome/150.0.0.0" },
    addEventListener: () => {},
    XMLHttpRequest: FakeXHR, WebSocket: FakeWebSocket,
    fetch: async url => { browserSends.push(String(url)); return new Response("browser"); },
    ipc: { postMessage: m => posted.push(m) },
  };
  sandbox.window = sandbox; sandbox.top = sandbox;
  vm.createContext(sandbox);
  vm.runInContext(source, sandbox);
  const api = () => posted.filter(m => m.startsWith("api:CAP:")).map(m => JSON.parse(m.slice(8)));
  const answer = async (id, a) => { sandbox.__answer(id, a); await new Promise(r => setTimeout(r, 5)); };
  return { w: sandbox, posted, api, answer, browserSends, realSockets };
}
const tick = () => new Promise(r => setTimeout(r, 5));
const ok = (status, body, headers = [["content-type", "application/json"]]) => ({ status, statusText: "", headers, body, base64: false });
let passed = 0;
const test = async (name, f) => { await f(); passed++; console.log("ok -", name); };

await test("an XHR to the API goes to RustCord and settles like a browser's", async () => {
  const p = makePage();
  const x = new p.w.XMLHttpRequest();
  const states = [], events = [];
  x.onreadystatechange = () => states.push(x.readyState);
  for (const t of ["loadstart", "progress", "load", "loadend"]) x.addEventListener(t, () => events.push(t));
  x.open("GET", "/api/v9/experiments?with_guild_experiments=true");
  x.setRequestHeader("X-Fingerprint", "f");
  x.send();
  await tick();
  const [req] = p.api();
  assert.equal(req.method, "GET");
  assert.equal(req.url, "https://discord.com/api/v9/experiments?with_guild_experiments=true");
  assert.deepEqual(req.headers, [["X-Fingerprint", "f"]]);
  assert.equal(req.body, null);
  assert.equal(req.referrer, "https://discord.com/login");
  assert.match(req.id, /^[0-9a-f]{16}-1$/);
  assert.equal(x.status, 0);
  await p.answer(req.id, ok(200, '{"fingerprint":"x"}'));
  assert.deepEqual(states, [1, 2, 3, 4]);
  assert.deepEqual(events, ["loadstart", "progress", "load", "loadend"]);
  assert.equal(x.status, 200);
  assert.equal(x.responseText, '{"fingerprint":"x"}');
  assert.equal(x.getResponseHeader("Content-Type"), "application/json");
  assert.equal(x.getAllResponseHeaders(), "content-type: application/json\r\n");
  assert.equal(p.browserSends.length, 0, "the browser sent it itself");
  // An answer twice, or for a request of another page load, does nothing.
  await p.answer(req.id, ok(500, ""));
  await p.answer("0000000000000000-1", ok(500, ""));
  assert.equal(x.status, 200);
});

await test("a sign-in answer RustCord holds never reaches the page, and nothing more is sent", async () => {
  const p = makePage();
  const x = new p.w.XMLHttpRequest();
  let settled = false;
  x.onreadystatechange = () => { if (x.readyState > 1) settled = true; };
  x.open("POST", "https://discord.com/api/v9/auth/login");
  x.setRequestHeader("Content-Type", "application/json");
  x.send('{"login":"a","password":"b"}');
  await tick();
  const [req] = p.api();
  assert.equal(req.body, '{"login":"a","password":"b"}');
  await p.answer(req.id, { held: true });
  await tick();
  assert.equal(settled, false);
  assert.ok(p.posted.some(m => m.startsWith("diag:CAP:signed in (login answer")));
  const y = new p.w.XMLHttpRequest();
  y.open("GET", "/api/v9/users/@me");
  y.send();
  const f = p.w.fetch("/api/v9/users/@me/settings-proto/1");
  await tick();
  assert.equal(p.api().length, 1, "a request after sign-in was passed on");
  assert.equal(p.browserSends.length, 0);
  assert.ok(p.posted.some(m => m.includes("held back the page's request after sign-in: GET /api/v9/users/@me ")));
  let done = false; f.then(() => (done = true), () => (done = true)); await tick();
  assert.equal(done, false);
});

await test("a 2FA answer reaches the page and is noted", async () => {
  const p = makePage();
  const x = new p.w.XMLHttpRequest();
  x.open("POST", "/api/v9/auth/login");
  x.send("{}");
  await tick();
  await p.answer(p.api()[0].id, ok(200, '{"mfa":true,"ticket":"t"}'));
  assert.equal(x.status, 200);
  assert.ok(p.posted.includes("diag:CAP:Discord asked for a 2FA code"));
});

await test("aborting while the answer is read stops its events", async () => {
  const p = makePage();
  const x = new p.w.XMLHttpRequest();
  const events = [];
  x.onreadystatechange = () => { events.push("rs" + x.readyState); if (x.readyState === 2) x.abort(); };
  for (const t of ["abort", "load", "loadend", "progress"]) x.addEventListener(t, () => events.push(t));
  x.open("GET", "/api/v9/experiments");
  x.send();
  await tick();
  await p.answer(p.api()[0].id, ok(200, "{}"));
  assert.deepEqual(events, ["rs1", "rs2", "rs4", "abort", "loadend"]);
  assert.equal(x.readyState, 0);
  assert.equal(x.status, 0);
});

await test("an object opened again drops the old request, and RustCord its answer", async () => {
  const p = makePage();
  const x = new p.w.XMLHttpRequest();
  x.open("GET", "/api/v9/one");
  x.send();
  x.open("GET", "/api/v9/two");
  x.send();
  await tick();
  // (Opened again before it went out: it never did.)
  assert.deepEqual(p.api().map(r => r.url), ["https://discord.com/api/v9/two"]);
  const z = new p.w.XMLHttpRequest();
  z.open("GET", "/api/v9/three");
  z.send();
  await tick();
  const three = p.api()[1];
  z.open("GET", "/api/v9/four");
  assert.ok(p.posted.includes("cancel:CAP:" + three.id));
  await p.answer(three.id, ok(200, "three"));
  assert.equal(z.readyState, 1);
  await p.answer(p.api()[0].id, ok(200, "two"));
  assert.equal(x.responseText, "two");
});

await test("the page names its load before it asks for anything", async () => {
  const p = makePage();
  const x = new p.w.XMLHttpRequest();
  x.open("GET", "/api/v9/experiments");
  x.send();
  await tick();
  const page = p.posted.findIndex(m => m.startsWith("page:CAP:"));
  const first = p.posted.findIndex(m => m.startsWith("api:CAP:"));
  assert.ok(page >= 0 && page < first);
  const tag = p.posted[page].slice("page:CAP:".length);
  assert.match(tag, /^[0-9a-f]{16}$/);
  assert.ok(p.api()[0].id.startsWith(tag + "-"));
});

await test("a request sent from the real open's own event goes to RustCord too", async () => {
  const p = makePage();
  const x = new p.w.XMLHttpRequest();
  let sent = false;
  x.onreadystatechange = () => { if (x.readyState === 1 && !sent) { sent = true; x.send(); } };
  x.open("GET", "/api/v9/experiments");
  await tick();
  assert.equal(p.browserSends.length, 0);
  assert.equal(p.api().length, 1);
});

await test("a request the page gives up on is cancelled at RustCord", async () => {
  const p = makePage();
  const x = new p.w.XMLHttpRequest();
  x.open("POST", "/api/v9/auth/login");
  x.send("{}");
  await tick();
  const [req] = p.api();
  x.abort();
  assert.ok(p.posted.includes("cancel:CAP:" + req.id));
  // Aborted before it went out: never passed on.
  const y = new p.w.XMLHttpRequest();
  y.open("POST", "/api/v9/auth/login");
  y.send("{}");
  y.abort();
  await tick();
  assert.equal(p.api().length, 1);
  // Timed out.
  const t = new p.w.XMLHttpRequest();
  let timedOut = false;
  t.addEventListener("timeout", () => (timedOut = true));
  t.timeout = 10;
  t.open("GET", "/api/v9/experiments");
  t.send();
  await new Promise(r => setTimeout(r, 30));
  assert.ok(timedOut);
  assert.ok(p.posted.includes("cancel:CAP:" + p.api()[1].id));
});

await test("only RustCord takes a login from an answer: one in a refusal is handed nowhere", async () => {
  const p = makePage();
  const x = new p.w.XMLHttpRequest();
  x.open("POST", "/api/v9/auth/login");
  x.send("{}");
  await tick();
  const token = "c".repeat(40) + ".dd.ee";
  await p.answer(p.api()[0].id, ok(400, JSON.stringify({ token, message: "x" })));
  assert.equal(x.status, 400);
  assert.ok(!p.posted.some(m => m.includes(token)));
});

await test("a failed request fails like a browser's", async () => {
  const p = makePage();
  const x = new p.w.XMLHttpRequest();
  const events = [];
  for (const t of ["error", "loadend"]) x.addEventListener(t, () => events.push(t));
  x.open("GET", "/api/v9/experiments");
  x.send();
  await tick();
  await p.answer(p.api()[0].id, { error: true });
  assert.deepEqual(events, ["error", "loadend"]);
  assert.equal(x.readyState, 4);
  assert.equal(x.status, 0);
});

await test("a typed response comes once all of it is there", async () => {
  const p = makePage();
  const x = new p.w.XMLHttpRequest();
  x.responseType = "json";
  let early;
  x.onreadystatechange = () => { if (x.readyState === 2) early = x.response; };
  x.open("GET", "/api/v9/experiments");
  x.send();
  await tick();
  await p.answer(p.api()[0].id, ok(200, '{"a":1}'));
  assert.equal(early, null);
  assert.deepEqual({ ...x.response }, { a: 1 });
  assert.throws(() => x.responseText);
});

await test("form bodies go as text, with a browser's type", async () => {
  const p = makePage();
  const x = new p.w.XMLHttpRequest();
  x.open("POST", "/api/v9/auth/fingerprint");
  x.send(new URLSearchParams({ a: "1", b: "2" }));
  await tick(); await tick();
  const [req] = p.api();
  assert.equal(req.body, "a=1&b=2");
  assert.deepEqual(req.headers, [["Content-Type", "application/x-www-form-urlencoded;charset=UTF-8"]]);
  assert.equal(p.browserSends.length, 0);
});

await test("a synchronous request to the API fails and never goes out from the page", async () => {
  const p = makePage();
  const x = new p.w.XMLHttpRequest();
  x.open("GET", "/api/v9/experiments", false);
  assert.throws(() => x.send(), e => e.name === "NetworkError");
  await tick();
  assert.equal(p.api().length + p.browserSends.length, 0);
});

await test("other requests stay the browser's, tracking ones fail at home", async () => {
  const p = makePage();
  const x = new p.w.XMLHttpRequest();
  x.open("GET", "https://discord.com/assets/a.js");
  x.send();
  assert.deepEqual(p.browserSends, ["https://discord.com/assets/a.js"]);
  const t = new p.w.XMLHttpRequest();
  let failed = false;
  t.addEventListener("error", () => (failed = true));
  t.open("POST", "/api/v9/science");
  t.send("{}");
  await tick();
  assert.ok(failed);
  assert.equal(p.api().length, 0);
});

await test("fetch goes to RustCord and gets a real Response", async () => {
  const p = makePage();
  const f = p.w.fetch("/api/v9/auth/location-metadata", { method: "post", headers: { "X-Fingerprint": "f" }, body: '{"x":1}' });
  await tick();
  const [req] = p.api();
  assert.equal(req.method, "POST");
  assert.deepEqual(req.headers, [["content-type", "text/plain;charset=UTF-8"], ["x-fingerprint", "f"]]);
  assert.equal(req.body, '{"x":1}');
  await p.answer(req.id, ok(200, '{"consent_required":false}'));
  const r = await f;
  assert.equal(r.status, 200);
  assert.equal(r.url, "https://discord.com/api/v9/auth/location-metadata");
  assert.deepEqual(await r.json(), { consent_required: false });
  const empty = p.w.fetch("/api/v9/x", { method: "DELETE" });
  await tick();
  await p.answer(p.api()[1].id, ok(204, "", []));
  assert.equal((await empty).status, 204);
});

await test("an aborted fetch rejects with its reason", async () => {
  const p = makePage();
  const c = new AbortController();
  const f = p.w.fetch("/api/v9/experiments", { signal: c.signal });
  await tick();
  c.abort();
  await assert.rejects(f, e => e.name === "AbortError");
  assert.ok(p.posted.includes("cancel:CAP:" + p.api()[0].id));
  await p.answer(p.api()[0].id, ok(200, "{}"));
});

await test("the gateway is a stand-in that hands over the token; the QR code's socket is real", async () => {
  const p = makePage();
  const ws = new p.w.WebSocket("wss://gateway.discord.gg/?encoding=json&v=9&compress=zlib-stream");
  assert.ok(ws instanceof p.w.WebSocket);
  assert.equal(ws.OPEN, 1);
  let opened = false;
  ws.onopen = () => { opened = true; ws.send(JSON.stringify({ op: 2, d: { token: "a".repeat(40) + ".bb.cc", capabilities: 1 } })); };
  await tick();
  assert.ok(opened);
  assert.ok(p.posted.includes("CAP:" + "a".repeat(40) + ".bb.cc"));
  let closed = null;
  ws.addEventListener("close", e => (closed = e.code));
  ws.close(1000);
  await tick();
  assert.equal(closed, 1000);
  assert.equal(p.realSockets.length, 0);
  new p.w.WebSocket("wss://remote-auth-gateway.discord.gg/?v=2");
  assert.deepEqual(p.realSockets, ["wss://remote-auth-gateway.discord.gg/?v=2"]);
});

await test("a request with the login is held, and the login handed over", async () => {
  const p = makePage();
  const x = new p.w.XMLHttpRequest();
  x.open("GET", "/api/v9/users/@me");
  x.setRequestHeader("Authorization", "b".repeat(50));
  x.send();
  await tick();
  assert.ok(p.posted.includes("CAP:" + "b".repeat(50)));
  assert.equal(p.api().length, 0);
});

await test("log paths name no codes", async () => {
  const p = makePage();
  p.posted.length = 0;
  const x = new p.w.XMLHttpRequest();
  x.open("POST", "/api/v9/auth/login");
  x.send("{}");
  await tick();
  await p.answer(p.api()[0].id, { held: true });
  const y = new p.w.XMLHttpRequest();
  y.open("GET", "/api/v9/invites/TgKP2PYwc8");
  y.send();
  assert.ok(p.posted.some(m => m.includes("GET /api/v9/invites/… ")), p.posted.join("\n"));
  // (A code that looks like a word, as a vanity invite's does.)
  const z = new p.w.XMLHttpRequest();
  z.open("GET", "/api/v9/invites/friends123?with_counts=true");
  z.send();
  assert.ok(!p.posted.some(m => m.includes("friends123")), p.posted.join("\n"));
});

console.log(passed + " passed");
