// A thrown WebGPU call can unwind past WASM without releasing its AppState
// borrow. Never re-enter that instance to attempt another frame.
export function standaloneRenderLoop({
  frame,
  request,
  halt,
  report,
  isHidden = () => false,
}) {
  let running = false;
  let stopped = false;
  const fail = (error) => {
    if (stopped) return;
    stopped = true;
    try { halt(); } finally { report(error); }
  };
  const tick = (time) => {
    if (stopped) return;
    if (!isHidden()) {
      try { frame(time); } catch (error) { fail(error); return; }
    }
    if (!stopped) request(tick);
  };
  return {
    start() {
      if (running || stopped) return;
      running = true;
      request(tick);
    },
    deviceLost() { fail(new Error("Galacto WebGPU device lost")); },
  };
}
