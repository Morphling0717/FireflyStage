import { motionValue, type MotionValue } from "framer-motion";

export type AudioBandSignals = {
  bass: MotionValue<number>;
  lowMid: MotionValue<number>;
  mid: MotionValue<number>;
  vocal: MotionValue<number>;
  treble: MotionValue<number>;
  spectrum: MotionValue<Uint8Array<ArrayBuffer>>;
};

export const currentTime = motionValue(0);
export const lyricCurrentTime = motionValue(0);
export const handoffProgress = motionValue(0);
export const handoffLyricCurrentTime = motionValue(0);

export const audioPower = motionValue(0);
export const bass = motionValue(0);
export const lowMid = motionValue(0);
export const mid = motionValue(0);
export const vocal = motionValue(0);
export const treble = motionValue(0);
export const spectrum = motionValue<Uint8Array<ArrayBuffer>>(new Uint8Array(128));

export const beatImpact = motionValue(0);
export const downbeatImpact = motionValue(0);

export const audioBands: AudioBandSignals = { bass, lowMid, mid, vocal, treble, spectrum };

export const playerBottomBarLiveOffset = motionValue(0);
export const ponderPointerX = motionValue(0);
export const ponderPointerY = motionValue(0);
