(() => {
  let readbackFailure;
  let reportReadbackFailure = () => {};
  window.galactoReportGpuReadbackFailure = (particles, bytes) => {
    if (
      !Number.isInteger(particles) ||
      particles < 256 ||
      particles > 163840 ||
      particles % 256 !== 0 ||
      bytes !== (particles / 256) * 16
    ) {
      return;
    }
    readbackFailure ||= {
      backend: "browser_webgpu",
      phase: "map_async",
      particles,
      bytes,
    };
    reportReadbackFailure();
  };
  const config = window.GALACTO_SENTRY_CONFIG;
  if (!config?.dsn) return;

  const loadSentry = () => {
    const script = document.createElement("script");
    // Self-hosted SDK bundle (tracing + the user-feedback widget; replay is included
    // but stays off via the 0 sample rates below). Served from our own origin rather
    // than Sentry's CDN so the feedback button and error monitoring don't depend on
    // that CDN being reachable — `?v=` is the vendored bundle's version, bumped only
    // when sentry-sdk.js is replaced.
    script.src = "/sentry-sdk.js?v=10.57.0";
    script.onload = () => {
      if (!window.Sentry) return;
      const scrubUrl = (value) => {
        if (!value || typeof value !== "string") return value;
        try {
          const url = new URL(value, window.location.origin);
          url.search = "";
          url.hash = "";
          return url.href;
        } catch {
          return value.split(/[?#]/, 1)[0];
        }
      };
      const scrubEvent = (event) => {
        if (event.request) {
          event.request.url = scrubUrl(event.request.url);
          delete event.request.query_string;
          delete event.request.cookies;
          delete event.request.data;
          if (event.request.headers) {
            for (const key of Object.keys(event.request.headers)) {
              const lowerKey = key.toLowerCase();
              if (
                lowerKey.includes("authorization") ||
                lowerKey.includes("cookie")
              ) {
                event.request.headers[key] = "[Filtered]";
              }
            }
          }
        }
        event.transaction = scrubUrl(event.transaction);
        event.tags = { ...event.tags, app: config.app || "galacto" };
        const firstException = event.exception?.values?.[0];
        const frames = firstException?.stacktrace?.frames || [];
        const fromWasmDescriptionBridge =
          firstException?.type === "TypeError" &&
          typeof firstException.value === "string" &&
          firstException.value.includes("reading 'description'") &&
          frames.some((frame) =>
            String(frame.function || "").startsWith("__wbg_description_"),
          );
        if (fromWasmDescriptionBridge) {
          event.fingerprint = ["galacto", "wasm-js-error-description-bridge"];
          event.exception.values[0].value =
            "WASM/JS error bridge tried to read Error.description";
          event.tags = {
            ...event.tags,
            wasm_bridge_failure: "error_description",
          };
        }
        const fromGpuCommandEncoder =
          firstException?.type === "InvalidStateError" &&
          typeof firstException.value === "string" &&
          firstException.value.startsWith("GPUCommandEncoder.");
        if (fromGpuCommandEncoder) {
          event.fingerprint = ["galacto", "webgpu-command-encoder-invalid-state"];
          event.tags = {
            ...event.tags,
            gpu_failure: "command_encoder",
          };
        }
        return event;
      };
      const configuredTracesSampleRate = Number(config.tracesSampleRate);
      const tracesSampleRate =
        Number.isFinite(configuredTracesSampleRate) &&
        configuredTracesSampleRate >= 0 &&
        configuredTracesSampleRate <= 1
          ? configuredTracesSampleRate
          : config.environment === "production"
            ? 0.05
            : 0;
      const integrations = [];
      if (typeof window.Sentry.browserTracingIntegration === "function") {
        integrations.push(
          window.Sentry.browserTracingIntegration({
            enableInp: true,
            instrumentNavigation: true,
            instrumentPageLoad: true,
          }),
        );
      }
      // User-feedback widget, attached to the control panel's own button rather than
      // auto-injecting a floating one (autoInject: false).
      if (typeof window.Sentry.feedbackIntegration === "function") {
        integrations.push(
          window.Sentry.feedbackIntegration({
            autoInject: false,
            colorScheme: "dark",
            enableScreenshot: false,
            showBranding: false,
            showEmail: false,
            showName: false,
            submitButtonLabel: "Send feedback",
            formTitle: "Send feedback",
            messagePlaceholder:
              "What's working, what's broken, or what you'd love to see?",
          }),
        );
      }

      window.Sentry.init({
        dsn: config.dsn,
        environment: config.environment || "production",
        release: config.release,
        sendDefaultPii: false,
        tracesSampleRate,
        integrations,
        // The feedback widget lazy-loads its modal/screenshot chunks on open from
        // `${cdnBaseUrl}/<version>/feedback-modal.min.js`. Point that at our own
        // origin (we vendor those chunks under /10.57.0/) so opening the form never
        // depends on Sentry's CDN being reachable.
        cdnBaseUrl: window.location.origin,
        replaysSessionSampleRate: 0,
        replaysOnErrorSampleRate: 0,
        beforeSend: scrubEvent,
        beforeSendTransaction: scrubEvent,
      });

      // One warning per page, including failures before the SDK finishes loading.
      // No adapter name, raw GPU error, URL, or user input enters this context.
      let readbackFailureReported = false;
      reportReadbackFailure = () => {
        if (!readbackFailure || readbackFailureReported) return;
        readbackFailureReported = true;
        try {
          window.Sentry.captureMessage("GPU core-statistics readback mapping failed", {
            level: "warning",
            fingerprint: ["galacto", "gpu-core-readback-map-failed"],
            tags: { gpu_failure: "readback_map" },
            contexts: { gpu_readback: readbackFailure },
          });
        } catch {
          // Telemetry failure must not stop the simulation.
        }
      };
      reportReadbackFailure();

      // Reveal the control panel's feedback button and make it open the form. The
      // button stays hidden until this runs, so it never appears as a dead control
      // when Sentry (or the feedback widget) is unavailable.
      const feedback =
        typeof window.Sentry.getFeedback === "function"
          ? window.Sentry.getFeedback()
          : null;
      if (feedback) {
        const attach = () => {
          const btn = document.getElementById("feedback-btn");
          if (!btn) return;
          try {
            feedback.attachTo(btn);
            btn.hidden = false;
          } catch {
            /* keep the button hidden if attach fails */
          }
        };
        if (document.readyState === "loading") {
          document.addEventListener("DOMContentLoaded", attach, { once: true });
        } else {
          attach();
        }
      }
    };
    document.head.appendChild(script);
  };

  if (navigator.onLine === false) {
    window.addEventListener("online", loadSentry, { once: true });
    return;
  }

  loadSentry();
})();
