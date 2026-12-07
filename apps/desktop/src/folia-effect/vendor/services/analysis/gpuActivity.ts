// Pure-frontend GPU activity state shim (FireflyStage runs zero offline AI GPU workloads).

let running = 0;
let lastEnd = Number.NEGATIVE_INFINITY;

export const noteGpuAnalysisUnit = (active: boolean, at = performance.now()): void => {
  running = Math.max(0, running + (active ? 1 : -1));
  if (!active) lastEnd = at;
};

export const isGpuAnalysisActive = (now = performance.now(), settleMs = 1000): boolean =>
  running > 0 || now - lastEnd < settleMs;
