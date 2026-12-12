// Only an opt-out preference persists; no identifiers or simulation values.
const counts = document.getElementById("usage-counts");
const preference = "galacto:counts";
const usageStatus = document.getElementById("usage-status");
let saveFailed = false;
function readChoice() {
  let reason = "Counts are off because of your browser settings.";
  try {
    counts.disabled = saveFailed || navigator.doNotTrack === "1" || Boolean(navigator.globalPrivacyControl);
    counts.checked = !counts.disabled && localStorage.getItem(preference) !== "off";
  } catch {
    counts.checked = false;
    counts.disabled = true;
    reason = "Counts are off. Browser storage is unavailable.";
  }
  document.getElementById("usage-choice").hidden = counts.disabled;
  usageStatus.hidden = !counts.disabled;
  usageStatus.textContent = saveFailed ? "Counts are off for this page. Your browser couldn’t save the change." : reason;
}

let visitTimer;
let visitLoaded = false;

function canCountVisit() {
  return location.hostname === "galacto.org" && !navigator.webdriver && counts.checked;
}

function syncVisitCount() {
  if (!canCountVisit()) {
    window.clearTimeout(visitTimer);
    visitTimer = undefined;
    const script = document.getElementById("visit-counter");
    if (script) {
      // Removing the script cannot unregister its page-hide callbacks. Block
      // late reports for this document without reloading a running simulation.
      const policy = document.createElement("meta");
      policy.httpEquiv = "Content-Security-Policy";
      policy.content = "connect-src 'self' https://*.sentry.io";
      document.head.appendChild(policy);
      script.remove();
    }
    return;
  }
  if (visitLoaded || visitTimer !== undefined) return;
  visitTimer = window.setTimeout(() => {
    visitTimer = undefined;
    readChoice();
    if (!canCountVisit()) return;
    const config = document.querySelector('meta[name="visit-config"]')?.getAttribute("content");
    if (!config) return;
    const script = document.createElement("script");
    script.id = "visit-counter";
    script.src = "https://static.cloudflareinsights.com/beacon.min.js";
    script.referrerPolicy = "no-referrer";
    script.setAttribute("data-cf-beacon", config);
    visitLoaded = true;
    document.head.appendChild(script);
  }, 8000);
}

let launchTimer;
function syncCounts() {
  readChoice();
  if (!counts.checked) window.clearTimeout(launchTimer);
  syncVisitCount();
}
syncCounts();
window.addEventListener("focus", syncCounts);
window.addEventListener("storage", syncCounts);
window.addEventListener("pageshow", syncCounts);
counts.addEventListener("change", () => {
  try {
    localStorage.setItem(preference, counts.checked ? "on" : "off");
  } catch {
    saveFailed = true;
  }
  syncCounts();
});

export function countAction(action) {
  syncCounts();
  if (!counts.checked || navigator.webdriver || location.hostname !== "galacto.org") return;
  void fetch("/api/usage", {
    method: "POST", credentials: "omit", referrerPolicy: "origin", redirect: "error",
    headers: { "X-Simulation-Action": action },
  }).catch(() => {});
}

export function countLaunch() {
  syncCounts();
  if (counts.checked) launchTimer = window.setTimeout(() => countAction("simulation_started"), 8000);
}
