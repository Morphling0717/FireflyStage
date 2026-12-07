import { getLiveDrumHitsSnapshot } from "../beatFx/beatFxLive";

export const DRUM_KICK = 0 as const;
export const DRUM_SNARE = 1 as const;
export const DRUM_HAT = 2 as const;

export type DrumHitKind = typeof DRUM_KICK | typeof DRUM_SNARE | typeof DRUM_HAT;

export interface DrumHits {
  times: Float32Array;
  strengths: Float32Array;
  kinds: Uint8Array;
  until?: number;
}

export const getDrumHits = (_key: string | null): DrumHits | null => {
  return getLiveDrumHitsSnapshot();
};

export const drumHitsSettled = (_key: string): boolean => false;
export const canRunDrumStem = (): boolean => false;
