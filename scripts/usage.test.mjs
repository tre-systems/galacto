import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { runInNewContext } from "node:vm";
import worker from "../static/_worker.js";

test("only known, same-origin, anonymous actions reach Antenna", async () => {
  const points = [];
  const env = { APP_USAGE: { writeDataPoint: (p) => points.push(p) } };
  const origin = "https://galacto.org";
  async function send(action, headers = {}, body) {
    const req = new Request(origin + "/api/usage", {
      method: "POST", headers: { origin, "X-Simulation-Action": action, ...headers }, body,
    });
    return (await worker.fetch(req, env)).status;
  }
  const event = "simulation_started";
  assert.equal(await send(event), 204);
  assert.equal(await send("arbitrary"), 400);
  assert.equal(await send(event, { origin: "https://example.com" }), 400);
  assert.equal(await send(event, {}, "extra"), 400);
  await send(event, { "Sec-GPC": "1" });
  await send(event, { DNT: "1" });
  assert.deepEqual(points, [{ indexes: ["galacto"], blobs: [event], doubles: [1] }]);
});

test("all pages use the same preference before loading visit analytics", async () => {
  for (const page of ["index", "engineering", "audio", "physics"]) {
    const html = await readFile(new URL(`../static/${page}.html`, import.meta.url), "utf8");
    assert.doesNotMatch(html, /cloudflareinsights\.com|data-cf-beacon/);
    assert.match(html, /name="visit-config"/);
    assert.match(html, /id="usage-counts"/);
    if (page !== "index") assert.match(html, /src="\/privacy\.js\?v=/);
  }
  const js = await readFile(new URL("../static/privacy.js", import.meta.url), "utf8");
  const timers = new Set();
  const inputs = new Map();
  const loaded = [];
  let saved = "off";
  const checkbox = { addEventListener: (type, fn) => inputs.set(type, fn) };
  const navigator = {};
  const context = {
    navigator, location: { hostname: "galacto.org" },
    localStorage: {
      getItem: () => saved,
      setItem: (_, value) => { saved = value; },
    },
    window: {
      setTimeout: fn => { timers.add(fn); return fn; },
      clearTimeout: fn => timers.delete(fn),
      addEventListener: (type, fn) => inputs.set(type, fn),
    },
    document: {
      getElementById: id => id === "usage-counts" ? checkbox :
        id === "visit-counter" ? loaded.find(el => el.id === id) : {},
      head: { appendChild: el => loaded.push(el) },
      createElement: () => ({ setAttribute() {}, remove() { delete this.id; } }),
      querySelector: () => ({ getAttribute: () => "{}" }),
    },
  };
  runInNewContext(js.replaceAll("export function", "function"), context);
  assert.equal(timers.size, 0);
  checkbox.checked = true;
  inputs.get("change")();
  assert.equal(timers.size, 1);
  navigator.globalPrivacyControl = true;
  inputs.get("focus")();
  assert.equal(timers.size, 0);
  navigator.globalPrivacyControl = false;
  inputs.get("focus")();
  for (const task of timers) task();
  assert.equal(loaded[0].id, "visit-counter");
  saved = "off";
  inputs.get("storage")();
  assert.equal(checkbox.checked, false);
  assert.equal(loaded[1].httpEquiv, "Content-Security-Policy");
  assert.doesNotMatch(loaded[1].content, /cloudflareinsights/);
});
