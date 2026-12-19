// The known page routes (extensionless, clean URLs). Anything else that looks
// like a page request gets a real 404 instead of falling back to the app shell.
const PAGES = new Set(["/", "/physics", "/engineering", "/audio"]);

const actions = new Set([
  "simulation_started",
  "parameters_changed",
  "audio_started",
  "scenario_spiral",
  "scenario_merger",
  "scenario_head_on",
  "scenario_retrograde",
  "scenario_minor",
  "scenario_group",
  "scenario_m51",
  "scenario_retrograde_flyby",
  "scenario_polar_flyby",
  "scenario_twin_flyby",
]);

// The action is a fixed category, never a seed, URL or user-supplied label.
async function usage(request, env) {
  const action = request.headers.get("X-Simulation-Action");
  if (request.method !== "POST" || (request.body && request.headers.get("content-length") !== "0") ||
      new URL(request.url).origin !== "https://galacto.org" ||
      request.headers.get("Origin") !== "https://galacto.org" ||
      !actions.has(action) || (request.body && await request.text())) return new Response(null, { status: 400 });
  if (request.headers.get("Sec-GPC") !== "1" && request.headers.get("DNT") !== "1") {
    env.APP_USAGE.writeDataPoint({
      indexes: ["galacto"],
      blobs: [action],
      doubles: [1],
    });
  }
  return new Response(null, { status: 204 });
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.pathname === "/api/usage") return usage(request, env);

    // Canonical host: redirect the legacy and www hostnames to the apex before
    // falling through to the static asset handler.
    if (url.hostname === "galacto.tre.systems" || url.hostname === "www.galacto.org") {
      url.protocol = "https:";
      url.hostname = "galacto.org";
      return Response.redirect(url.toString(), 301);
    }

    // Real 404 for unknown page routes. Asset requests (anything with a file
    // extension, e.g. /og-card.png, /robots.txt) and the known pages are served
    // normally; only an extensionless unknown path gets the 404 page, so crawlers
    // see a true 404 rather than a 200 duplicate of the home page.
    const accept = request.headers.get("accept") || "";
    if (
      (request.method === "GET" || request.method === "HEAD") &&
      accept.includes("text/html")
    ) {
      const path = url.pathname.replace(/\/+$/, "") || "/";
      const isAsset = path.split("/").pop().includes(".");
      if (!isAsset && !PAGES.has(path)) {
        const res = await env.ASSETS.fetch(new URL("/404.html", url));
        return new Response(res.body, { status: 404, headers: res.headers });
      }
    }

    return env.ASSETS.fetch(request);
  },
};
