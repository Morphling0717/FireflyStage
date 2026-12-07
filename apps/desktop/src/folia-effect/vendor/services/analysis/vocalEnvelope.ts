// Lightweight VocalEnvelope shim for FireflyStage's pure-Rust live audio pipeline.
// Returning `null` from `getVocalEnvelope` activates Nebbia's built-in live `VocalEnergy`
// adaptive band normalizer fed at 60fps by Rust `firefly-audiocap` `audioBands.vocal` (1-3.5 kHz)
// alongside live Rust `drumHits` kick detection — zero offline htdemucs AI model needed.

export const VOCAL_FPS = 50;

export interface VocalEnvelope {
  fps: number;
  db: Float32Array;
  top: number;
  onsets: Uint32Array;
  from?: number;
}

export const getVocalEnvelope = (_key: string | null): VocalEnvelope | null => null;

export const loadStoredVocalEnvelope = async (_key: string): Promise<VocalEnvelope | null> => null;

export const rememberVocalEnvelope = async (_key: string, _envelope: VocalEnvelope): Promise<void> => {};
