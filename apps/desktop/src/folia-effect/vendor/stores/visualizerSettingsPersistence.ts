// Lightweight tuning persistence shim for OBS `/effect.html` (authoritative config comes from Rust server).

export function readStoredTuning<T>({ defaults }: { defaults: T; storage?: unknown }): T {
  return defaults;
}
