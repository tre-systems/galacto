import test from "node:test";
import assert from "node:assert/strict";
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
