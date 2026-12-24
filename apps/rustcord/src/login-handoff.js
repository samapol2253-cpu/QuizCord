// Adapted from Serein (crates/platform/src/login-handoff.js), MIT OR Apache-2.0.
// Runs only in RustCord's own, freshly created (incognito) login webview.
// Discord performs the entire login / 2FA / captcha / passkey / QR flow itself.
// What it asks of Discord's API, RustCord asks for it, on RustCord's own
// connection (see "Discord's API" below), so the login Discord hands out is
// RustCord's from the start. The token goes to RustCord over the webview's
// private IPC channel, never to the page: the page never connects as a client.
(() => {
  if (window !== window.top || location.origin !== "https://discord.com") return;
  const capability = "__RUSTCORD_LOGIN_CAPABILITY__";
  let delivered = false;
  // Set when Discord answers the login with a suspended account's token: that
  // one only opens Discord's appeal pages, so it is never handed over.
  let suspended = false;

  // Every login page starts signed out. The pages one RustCord run opens share
  // the engine's private storage, so a page would otherwise sign in by itself
  // with the login an earlier page left there, even one Discord has ended.
  // (A new page has empty sessionStorage; the page's own reloads keep it.)
  try {
    if (sessionStorage.getItem("rustcord-login") === null) {
      localStorage.clear();
      sessionStorage.setItem("rustcord-login", "1");
    }
  } catch {}
  const apiPath = value => {
    try {
      const url = new URL(value, location.href);
      return url.origin === "https://discord.com" && /^\/api\/v\d+\//.test(url.pathname) ? url.pathname : null;
    } catch { return null; }
  };
  const allowed = value => apiPath(value) !== null;
  // Login endpoints (password, passkey/WebAuthn, MFA, QR ticket) answer with the token.
  const isAuth = value => /^\/api\/v\d+\/(auth\/|users\/@me\/remote-auth\/login)/.test(apiPath(value) || "");

  // Discord's page reports what you do on it: its "science" events, metrics
  // and error reports. RustCord sends none of that anywhere else, and not from
  // this page either. Those requests end the way they do behind a content
  // blocker (a failed request, which the page is built to shrug off); nothing
  // leaves the PC. Signing in itself is untouched.
  const isTracking = value => {
    try {
      const url = new URL(value, location.href);
      return url.origin === "https://discord.com" && /^\/(api\/v\d+\/(science|metrics)|error-reporting-proxy)(\/|$)/.test(url.pathname);
    } catch { return false; }
  };
  const failLocally = xhr => setTimeout(() => {
    try {
      Object.defineProperty(xhr, "readyState", { value: 4, configurable: true });
      Object.defineProperty(xhr, "status", { value: 0, configurable: true });
      for (const type of ["readystatechange", "error", "loadend"]) xhr.dispatchEvent(new ProgressEvent(type));
    } catch {}
  }, 0);

  // Status lines for RustCord: `diag` goes to its log, `note` is also shown
  // above the page. Never credential data.
  const post = kind => message => { try { window.ipc.postMessage(kind + capability + String(message).slice(0, 300)); } catch {} };
  const diag = post("diag:");
  const note = post("note:");

  // For logins Discord ends at once (#75, #37), the log says how the login
  // reached RustCord, and which login each step used. A login is only ever
  // named by a tag: the first 8 hex digits of its SHA-256, as RustCord's own
  // log names it. Never the token itself.
  const started = performance.now();
  const since = () => Math.round(performance.now() - started) + " ms";
  const tags = new Set();
  const sawLogin = (value, where) => {
    if (typeof value !== "string" || value.length < 16) return;
    crypto.subtle.digest("SHA-256", new TextEncoder().encode(value)).then(d => {
      const tag = Array.from(new Uint8Array(d).slice(0, 4), b => b.toString(16).padStart(2, "0")).join("");
      if (!tags.has(tag)) {
        tags.add(tag);
        diag("page used login " + tag + " (" + where + ", " + since() + ")");
      }
    }).catch(() => {});
  };
  let traced = 0;
  // A path for the log, as RustCord's own log writes one: IDs as ":id", and
  // what isn't a route's own word (codes, tickets, keys) as "…", as is what
  // follows a word a code follows, even one that looks like a word.
  const shape = url => {
    try {
      const part = p => /^\d{7,}$/.test(p) ? ":id" : /^\d*$/.test(p) || (p.length <= 32 && /^[@a-z][a-z0-9_-]*$/.test(p)) ? p : "…";
      let codeNext = false;
      return new URL(url, location.href).pathname.split("/").map(p => {
        const shaped = codeNext && p ? "…" : part(p);
        codeNext = ["invites", "invite", "gift-codes", "gifts", "templates"].includes(p);
        return shaped;
      }).join("/");
    } catch { return "?"; }
  };
  // What the page still asks for once the login is RustCord's: held back
  // (never sent, never answered), and the first few named in the log.
  const heldAfterSignIn = (method, url) => {
    if (traced++ < 25) diag("held back the page's request after sign-in: " + String(method || "GET").toUpperCase() + " " + shape(url) + " (" + since() + ")");
  };
  // The browser's languages and time zone, which Discord's page sends with
  // the login (system_locale, Accept-Language, X-Discord-Timezone): RustCord's
  // own requests send the same, or Discord sees the login change hands
  // (#153). Language tags, a zone name and the account's language only.
  const env = extra => {
    try {
      const zone = Intl.DateTimeFormat().resolvedOptions().timeZone || null;
      window.ipc.postMessage("env:" + capability + JSON.stringify(Object.assign({ languages: [...navigator.languages], zone }, extra)));
    } catch {}
  };
  env({});
  diag("page loaded: " + location.pathname);
  // How the page presents itself to Discord (and to its captcha): the browser
  // the user agent names, and the one the client hints name. Nothing personal.
  try {
    const hints = navigator.userAgentData ? navigator.userAgentData.brands.map(b => b.brand + " " + b.version).join(", ") : "none";
    diag("page identity: " + (navigator.userAgent.match(/(Chrome|Edg|Firefox|Version)\/\d+/g) || []).join(" ") + "; client hints: " + hints);
  } catch {}

  // `how`: from the login answer, or from a request the page made with it.
  const deliver = (value, how) => {
    if (delivered || suspended || typeof value !== "string" || value.length < 16 || value.length > 2048 || /\s/.test(value)) return;
    delivered = true;
    diag("signed in (" + how + ", " + since() + ")");
    sawLogin(value, how);
    window.ipc.postMessage(capability + value);
  };
  // What a sign-in answer that reaches the page says: what Discord wants
  // first, or that the account is suspended. (Which answer signs in, RustCord
  // decides as it reads it; one that does never comes here.)
  const inspectAuth = (status, text) => {
    let data = null;
    try { data = JSON.parse(text); } catch { return; }
    if (!data || typeof data !== "object") return;
    if (typeof data.suspended_user_token === "string") {
      suspended = true;
      return note("Discord has suspended this account. Log in on discord.com to see why and to appeal.");
    }
    if (data.mfa === true) return diag("Discord asked for a 2FA code");
    if (data.captcha_key) return diag("Discord asked for a captcha");
    if (status >= 400) diag("Discord answered " + status + " " + (data.message || ""));
  };

  // Discord's API. Discord watches which client uses a login. One this
  // page's browser engine signed in with and RustCord used a second later is
  // a login changing hands: another connection, other cookies, and another
  // browser in its properties (the page names its engine by its client hints
  // and vendor: "Edge" in WebView2, "Safari" in WebKitGTK). Discord ended
  // such logins moments after they started (#153). So the page's requests to
  // Discord's API go to RustCord, which makes them on its own connection to
  // discord.com, as itself, and gives the page Discord's answer as it came.
  // None goes out from the page itself. The login is born in the client that
  // uses it, as in a browser tab. An answer that carries the login stops at
  // RustCord, which reads it there: the page never holds it, so it never
  // starts Discord's app with it. RustCord makes only what the page asks for.
  const answerName = "__RUSTCORD_ANSWER__";
  const maxRequest = __RUSTCORD_MAX_REQUEST__;
  // (A tag per page load: an answer meant for an earlier load of the page
  // never settles a request of this one.)
  const pageLoad = Array.from(crypto.getRandomValues(new Uint8Array(8)), b => b.toString(16).padStart(2, "0")).join("");
  // (Said first: RustCord then drops what an earlier load asked for.)
  try { window.ipc.postMessage("page:" + capability + pageLoad); } catch {}
  const waiting = new Map();
  let lastId = 0;
  try {
    Object.defineProperty(window, answerName, {
      value: (id, answer) => {
        const take = waiting.get(id);
        if (take) take(answer);
      },
    });
  } catch {}
  // Resolves to Discord's answer ({status, statusText, headers, body,
  // base64}), {held} (it signed in: the login is RustCord's) or {error}, and
  // never rejects. One RustCord doesn't answer in time fails, as a request
  // to a silent server does. `call.cancel()` gives up on it: RustCord drops
  // its answer then, a sign-in's too (the page has moved on from it).
  const relay = (method, url, headers, body, call) => new Promise(resolve => {
    const id = pageLoad + "-" + (++lastId);
    let timer = 0;
    const answer = a => {
      if (!waiting.delete(id)) return;
      clearTimeout(timer);
      resolve(a);
    };
    waiting.set(id, answer);
    call.cancel = () => {
      if (!waiting.has(id)) return;
      try { window.ipc.postMessage("cancel:" + capability + id); } catch {}
      answer({ error: true });
    };
    timer = setTimeout(call.cancel, 90000);
    const message = JSON.stringify({ id, method, url, headers, body, referrer: location.href.split("#")[0] });
    if (new TextEncoder().encode(message).length > maxRequest) return answer({ error: true });
    try { window.ipc.postMessage("api:" + capability + message); } catch { answer({ error: true }); }
  });
  const bytesOf = a => a.base64 ? Uint8Array.from(atob(a.body), c => c.charCodeAt(0)) : new TextEncoder().encode(a.body);
  const textOf = a => a.base64 ? new TextDecoder().decode(bytesOf(a)) : a.body;
  // Whether the page goes without an answer: it signed in (RustCord has the
  // login), or the login is RustCord's already. What a sign-in answer that
  // reaches the page says (a 2FA code wanted, a captcha) goes to the log.
  const withheld = (url, a) => {
    if (a.held) {
      if (!delivered) {
        delivered = true;
        diag("signed in (login answer, " + since() + ")");
      }
      return true;
    }
    if (delivered) return true;
    if (!a.error && isAuth(url)) { try { inspectAuth(a.status, textOf(a)); } catch {} }
    return delivered;
  };
  const bodiless = method => method === "GET" || method === "HEAD";
  // A body that isn't text (form data, a blob, search params) as text, with
  // the type a browser gives it unless the page named one.
  const asText = async (body, headers) => {
    if (body === null || body === undefined) return null;
    if (typeof body === "string") return body;
    const request = new Request(location.origin + "/", { method: "POST", body });
    const type = request.headers.get("content-type");
    if (type && !headers.some(([n]) => n.toLowerCase() === "content-type")) headers.push(["Content-Type", type]);
    return request.text();
  };

  // XMLHttpRequest (Discord's page mostly uses this). A request to Discord's
  // API is opened on the real object (which checks it as usual) but never
  // sent from it: RustCord makes it, and the answer is put on the object as
  // the browser would put it, with the same states and events.
  const XHR = XMLHttpRequest.prototype;
  const { open, send, setRequestHeader: setHeader, abort } = XHR;
  const urls = new WeakMap();
  const relayed = new WeakMap();
  const OWN = ["readyState", "status", "statusText", "response", "responseText", "responseXML", "responseURL", "getResponseHeader", "getAllResponseHeaders"];
  const put = (xhr, values, getters = {}) => {
    for (const [name, value] of Object.entries(values)) Object.defineProperty(xhr, name, { value, configurable: true });
    for (const [name, get] of Object.entries(getters)) Object.defineProperty(xhr, name, { get, configurable: true });
  };
  const fire = (xhr, type, size) => {
    try {
      xhr.dispatchEvent(type === "readystatechange" ? new Event(type) : new ProgressEvent(type, size === undefined ? {} : { lengthComputable: true, loaded: size, total: size }));
    } catch {}
  };
  const isText = xhr => xhr.responseType === "" || xhr.responseType === "text";
  // (responseText is only there for a text response, as in a browser.)
  const textOnly = (xhr, text) => () => {
    if (!isText(xhr)) throw new DOMException("The value is only accessible if the object's 'responseType' is '' or 'text'.", "InvalidStateError");
    return text();
  };
  // Failed, timed out or aborted.
  const end = (xhr, call, type) => {
    if (call.done) return;
    call.done = true;
    clearTimeout(call.timer);
    if (call.cancel) call.cancel();
    put(xhr, { readyState: 4, status: 0, statusText: "", responseURL: "", responseXML: null, getResponseHeader: () => null, getAllResponseHeaders: () => "" },
      { response: () => (isText(xhr) ? "" : null), responseText: textOnly(xhr, () => "") });
    const current = () => relayed.get(xhr) === call;
    fire(xhr, "readystatechange");
    if (!current()) return;
    fire(xhr, type);
    if (!current()) return;
    fire(xhr, "loadend");
    if (type === "abort" && current()) put(xhr, { readyState: 0 });
  };
  const settle = (xhr, call, a) => {
    clearTimeout(call.timer);
    const headers = a.headers.map(([name, value]) => [name.toLowerCase(), value]);
    const header = name => {
      const wanted = String(name).toLowerCase();
      const values = headers.filter(([n]) => n === wanted).map(([, v]) => v);
      return values.length ? values.join(", ") : null;
    };
    const text = call.method === "HEAD" ? "" : textOf(a);
    let typed;
    // Nothing before the body comes, and a typed response only once all of
    // it is there.
    const response = () => {
      if (xhr.readyState < 3 || (xhr.readyState === 3 && !isText(xhr))) return isText(xhr) ? "" : null;
      if (typed === undefined) {
        const type = xhr.responseType;
        if (type === "" || type === "text") typed = text;
        else if (type === "json") { try { typed = JSON.parse(text); } catch { typed = null; } }
        else if (type === "arraybuffer") typed = bytesOf(a).buffer;
        else if (type === "blob") typed = new Blob([bytesOf(a)], { type: header("content-type") || "" });
        else typed = null;
      }
      return typed;
    };
    put(xhr, {
      readyState: 2, status: a.status, statusText: a.statusText, responseURL: call.url, responseXML: null,
      getResponseHeader: header, getAllResponseHeaders: () => headers.map(([n, v]) => n + ": " + v + "\r\n").join(""),
    }, { response, responseText: textOnly(xhr, () => (xhr.readyState < 3 ? "" : text)) });
    // (A handler may abort it or open the object again for another request:
    // then this one's events stop.)
    const live = () => relayed.get(xhr) === call && !call.done;
    fire(xhr, "readystatechange");
    if (!live()) return;
    put(xhr, { readyState: 3 });
    fire(xhr, "readystatechange");
    if (!live()) return;
    fire(xhr, "progress", text.length);
    if (!live()) return;
    // (From here on an abort finds it finished, as in a browser.)
    call.done = true;
    put(xhr, { readyState: 4 });
    fire(xhr, "readystatechange");
    if (relayed.get(xhr) !== call) return;
    fire(xhr, "load", text.length);
    if (relayed.get(xhr) !== call) return;
    fire(xhr, "loadend", text.length);
  };
  XHR.open = function(method, url, ...rest) {
    for (const name of OWN) delete this[name];
    const before = relayed.get(this);
    if (before) {
      before.done = true;
      clearTimeout(before.timer);
      if (before.cancel) before.cancel();
    }
    relayed.delete(this);
    urls.set(this, String(url));
    // (Before the real open: its readystatechange may send at once, or
    // open the object again.)
    const call = allowed(String(url))
      ? { method: String(method).toUpperCase(), url: new URL(String(url), location.href).href, headers: [], sync: rest.length > 0 && !rest[0] }
      : null;
    if (call) relayed.set(this, call);
    try {
      return open.call(this, method, url, ...rest);
    } catch (e) {
      if (call && relayed.get(this) === call) relayed.delete(this);
      throw e;
    }
  };
  XHR.setRequestHeader = function(name, value) {
    if (allowed(urls.get(this)) && String(name).toLowerCase() === "authorization") {
      deliver(value, "page request");
      sawLogin(value, "page request");
    }
    setHeader.call(this, name, value);
    const call = relayed.get(this);
    if (call) {
      const same = call.headers.find(([n]) => n.toLowerCase() === String(name).toLowerCase());
      if (same) same[1] += ", " + String(value);
      else call.headers.push([String(name), String(value)]);
    }
  };
  XHR.send = function(body) {
    const url = urls.get(this);
    if (isTracking(url)) { failLocally(this); return; }
    const call = relayed.get(this);
    if (!call) return send.call(this, body);
    if (call.sent) throw new DOMException("Failed to execute 'send' on 'XMLHttpRequest': The object's state must be OPENED.", "InvalidStateError");
    call.sent = true;
    // (Discord's page makes no synchronous requests: one to its API fails.)
    if (call.sync) throw new DOMException("Failed to execute 'send' on 'XMLHttpRequest': RustCord passes on asynchronous requests only.", "NetworkError");
    if (delivered) return heldAfterSignIn(call.method, call.url);
    // (Aborted, timed out or opened again: nothing more of it, nor is it
    // passed on if that came before.)
    const gone = () => call.done || relayed.get(this) !== call;
    fire(this, "loadstart");
    if (gone()) return;
    if (this.timeout > 0) call.timer = setTimeout(() => end(this, call, "timeout"), this.timeout);
    const text = bodiless(call.method) ? Promise.resolve(null) : Promise.resolve().then(() => asText(body, call.headers));
    text.then(text => (gone() ? { error: true } : delivered ? { held: true } : relay(call.method, call.url, call.headers, text, call)), () => ({ error: true })).then(answer => {
      if (gone()) return;
      if (withheld(call.url, answer)) return clearTimeout(call.timer);
      if (answer.error) return end(this, call, "error");
      settle(this, call, answer);
    });
  };
  XHR.abort = function() {
    const call = relayed.get(this);
    if (call && call.sent && !call.done) end(this, call, "abort");
    return abort.call(this);
  };

  // fetch, the same way. (The request is read as the browser reads it: its
  // method, headers, body and signal, whatever form the page gave them in.)
  const originalFetch = window.fetch;
  window.fetch = function(input, init) {
    const url = input instanceof Request ? input.url : String(input);
    if (isTracking(url)) return Promise.reject(new TypeError("Failed to fetch"));
    if (!allowed(url)) return originalFetch.apply(this, arguments);
    let request;
    try { request = new Request(input instanceof Request ? input : new URL(url, location.href).href, init); } catch (e) { return Promise.reject(e); }
    const authorization = request.headers.get("authorization");
    deliver(authorization, "page request");
    sawLogin(authorization, "page request");
    const { method, signal } = request;
    const target = request.url;
    if (delivered) { heldAfterSignIn(method, target); return new Promise(() => {}); }
    const reason = () => (signal.reason !== undefined ? signal.reason : new DOMException("signal is aborted without reason", "AbortError"));
    if (signal.aborted) return Promise.reject(reason());
    return new Promise((resolve, reject) => {
      let over = false;
      const call = {};
      const stop = () => {
        if (over) return;
        over = true;
        if (call.cancel) call.cancel();
        reject(reason());
      };
      signal.addEventListener("abort", stop, { once: true });
      const body = bodiless(method) || request.body === null ? Promise.resolve(null) : request.text();
      body.then(text => (over ? { error: true } : delivered ? { held: true } : relay(method, target, [...request.headers], text, call)), () => ({ error: true })).then(a => {
        signal.removeEventListener("abort", stop);
        if (over || withheld(target, a)) return;
        over = true;
        if (a.error) return reject(new TypeError("Failed to fetch"));
        try {
          const empty = method === "HEAD" || [101, 103, 204, 205, 304].includes(a.status);
          const response = new Response(empty ? null : a.base64 ? bytesOf(a) : a.body, { status: a.status, statusText: a.statusText, headers: a.headers });
          Object.defineProperty(response, "url", { value: target });
          resolve(response);
        } catch { reject(new TypeError("Failed to fetch")); }
      });
    });
  };

  // (Beacons are how a page reports on its way out. A refused one is `false`.)
  if (navigator.sendBeacon) {
    const beacon = navigator.sendBeacon.bind(navigator);
    navigator.sendBeacon = (url, data) => isTracking(url) ? false : beacon(url, data);
  }

  // The page is a login form and nothing more: no session starts here. Its
  // socket to Discord's gateway is a stand-in that never connects. It "opens"
  // at once, as web's IDENTIFY (or RESUME) goes out on open, and that only
  // hands RustCord the token: how a QR code login, whose token the page
  // decrypts itself, gets through. The QR code's own connection
  // (remote-auth-gateway) is a real one. (Discord web speaks JSON here.)
  const isGateway = value => {
    try {
      const host = new URL(value).hostname;
      return host.endsWith(".discord.gg") && host !== "remote-auth-gateway.discord.gg";
    } catch { return false; }
  };
  let heldBack = 0;
  const RealWebSocket = window.WebSocket;
  class HeldBackSocket extends EventTarget {
    constructor(url) {
      super();
      const own = { url: new URL(url).href, readyState: 0, protocol: "", extensions: "", bufferedAmount: 0, binaryType: "blob", onopen: null, onmessage: null, onerror: null, onclose: null };
      // (Own fields: the WebSocket ones it inherits only work on a real socket.)
      for (const [name, value] of Object.entries(own)) Object.defineProperty(this, name, { value, writable: true, enumerable: true, configurable: true });
      diag("kept the page from connecting to Discord's gateway (" + since() + ")");
      setTimeout(() => {
        if (this.readyState !== 0) return;
        this.readyState = 1;
        this.fire(new Event("open"));
      }, 0);
    }
    fire(event) {
      this.dispatchEvent(event);
      const handler = this["on" + event.type];
      if (typeof handler === "function") {
        try { handler.call(this, event); } catch (e) { setTimeout(() => { throw e; }); }
      }
    }
    send(data) {
      if (this.readyState === 0) throw new DOMException("Failed to execute 'send' on 'WebSocket': Still in CONNECTING state.", "InvalidStateError");
      if (this.readyState !== 1) return;
      let payload = null;
      try { payload = typeof data === "string" ? JSON.parse(data) : null; } catch {}
      if (payload && (payload.op === 2 || payload.op === 6) && payload.d) {
        deliver(payload.d.token, "gateway");
        sawLogin(payload.d.token, "gateway op " + payload.op);
      }
      if (heldBack++ < 6) diag("held back the page's gateway op " + (payload ? payload.op : "?") + " (" + since() + ")");
    }
    close(code, reason) {
      if (this.readyState >= 2) return;
      this.readyState = 3;
      setTimeout(() => this.fire(new CloseEvent("close", { code: code === undefined ? 1005 : code, reason: reason === undefined ? "" : String(reason), wasClean: true })), 0);
    }
  }
  // (So it passes for a WebSocket: `instanceof`, and the state constants.)
  Object.setPrototypeOf(HeldBackSocket.prototype, RealWebSocket.prototype);
  const PageWebSocket = new Proxy(RealWebSocket, {
    construct(target, args, newTarget) {
      if (isGateway(args[0])) return new HeldBackSocket(args[0]);
      return Reflect.construct(target, args, newTarget === PageWebSocket ? target : newTarget);
    },
  });
  window.WebSocket = PageWebSocket;

  // Passkeys. In this embedded engine, passkey *autofill* ("conditional mediation")
  // doesn't wait for you to pick a passkey: it answers immediately, Discord rejects
  // that ("Credential not discoverable or invalid") and the page's passkey sign-in
  // gets stuck. So tell the page autofill isn't available; the "sign in with a
  // passkey" link (a normal Windows Hello prompt) still works.
  if (window.PublicKeyCredential) {
    try { PublicKeyCredential.isConditionalMediationAvailable = () => Promise.resolve(false); } catch {}
    const caps = PublicKeyCredential.getClientCapabilities;
    if (typeof caps === "function") {
      try {
        PublicKeyCredential.getClientCapabilities = () =>
          caps.call(PublicKeyCredential).then(c => Object.assign({}, c, { conditionalGet: false }));
      } catch {}
    }
  }
  if (navigator.credentials && navigator.credentials.get) {
    const get = navigator.credentials.get.bind(navigator.credentials);
    navigator.credentials.get = function(options) {
      const passkey = !!(options && options.publicKey);
      // "conditional" = the page's silent autofill request; "modal" = the passkey link.
      const auto = !!(options && options.mediation === "conditional");
      if (passkey && auto) {
        // Decline autofill the way a browser does when you dismiss it, so the
        // page moves on (and keeps the passkey link enabled).
        return Promise.reject(new DOMException("Passkey autofill isn't available.", "NotAllowedError"));
      }
      if (passkey) diag("passkey: waiting for Windows Hello");
      return get(options).then(result => {
        if (passkey) diag(result ? "passkey accepted" : "passkey: Windows returned no passkey");
        return result;
      }, error => {
        const name = error && error.name;
        if (passkey) {
          // Closing the Windows Hello prompt is a NotAllowedError: nothing to report.
          const report = name === "NotAllowedError" || name === "AbortError" ? diag : note;
          report("Passkey sign-in failed: " + name + " " + (error && error.message || ""));
        }
        throw error;
      });
    };
  }
  addEventListener("DOMContentLoaded", () => {
    if (typeof PublicKeyCredential === "undefined") note("Passkeys aren't available here. Log in with the QR code or your email and password.");
  });
})();
