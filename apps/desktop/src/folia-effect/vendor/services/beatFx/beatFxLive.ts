import { beatImpact, downbeatImpact } from "../../stores/motionSignals";
import { BEAT_EFFECT_IDS } from "./beatEffects";
import type { BeatFxEvent } from "./clock";

// FireflyStage Pure-Rust Live Beat Bridge:
// Replaces Folia's offline 200MB ONNX/HTDemucs beat analysis with zero-latency real-time
// spectral-flux beat, downbeat, and vocal onset impulses streamed from Rust `firefly-audiocap`.

export type BeatFxSourceKind = "none" | "rust-live" | "loading";

const ALL_EFFECT_IDS: readonly string[] = Object.values(BEAT_EFFECT_IDS);

let currentTrackKey: string | null = null;
let currentHeardTime: number | null = null;
let hearing = false;
let audioReactiveEnabled = true;
let strengthScale = 1.0;

const intensities = { beat: 1, downbeat: 1 };
const firedCounts = { beats: 0, downbeats: 0 };
let lastBeat: BeatFxEvent | null = null;
let lastDownbeat: BeatFxEvent | null = null;
let lastBeatSeq = 0;
let lastDownbeatSeq = 0;
let lastVocalOnsetSeq = 0;
let beatPeriod = 0.5;
let lastBeatWallMs = 0;
let rotationSign = 1;
const MAX_LIVE_EVENTS = 256;
const liveEvents: BeatFxEvent[] = [];

// Rolling live drum hits buffer (kick / snare / hat) for Pendolo, Tempera, Machi
const MAX_DRUM_HITS = 256;
const drumTimesBuf: number[] = [];
const drumStrengthsBuf: number[] = [];
const drumKindsBuf: number[] = [];

// Rolling live vocal onset tracker for Nebbia raindrop bursts
const MAX_VOCAL_ONSETS = 128;
const vocalOnsetTimes: number[] = [];
let latestVocalLevel = 0;

export interface FireflyRustBeatPacket {
  active: boolean;
  bass: number;        // 0..1
  mid: number;         // 0..1
  vocal: number;       // 0..1
  treble: number;      // 0..1
  beatPulse: number;   // 0..1
  downbeatPulse: number; // 0..1
  beatSeq: number;
  downbeatSeq: number;
  vocalOnsetSeq: number;
}

export function resetFireflyBeatTrack(key: string | null) {
  currentTrackKey = key;
  currentHeardTime = 0;
  lastBeat = null;
  lastDownbeat = null;
  liveEvents.length = 0;
  drumTimesBuf.length = 0;
  drumStrengthsBuf.length = 0;
  drumKindsBuf.length = 0;
  vocalOnsetTimes.length = 0;
  latestVocalLevel = 0;
  beatImpact.set(0);
  downbeatImpact.set(0);
}

export function configureFireflyBeatBridge(enabled: boolean, strength: number) {
  audioReactiveEnabled = enabled;
  strengthScale = Number.isFinite(strength) ? Math.max(0, Math.min(2, strength)) : 1.0;
  intensities.beat = strengthScale;
  intensities.downbeat = strengthScale;
  if (!enabled) {
    beatImpact.set(0);
    downbeatImpact.set(0);
  }
}

export function pushFireflyRustBeatFrame(
  pkt: FireflyRustBeatPacket,
  lyricTimeSec: number,
  isPlaying: boolean,
  nowMs: number,
) {
  hearing = isPlaying && pkt.active;
  currentHeardTime = isPlaying ? lyricTimeSec : currentHeardTime;
  latestVocalLevel = pkt.vocal;

  if (!audioReactiveEnabled || !isPlaying || !pkt.active) {
    beatImpact.set(0);
    downbeatImpact.set(0);
    return;
  }

  beatImpact.set(pkt.beatPulse * strengthScale);
  downbeatImpact.set(pkt.downbeatPulse * strengthScale);

  const totalEnergy = Math.max(1e-4, pkt.bass + pkt.mid + pkt.treble);
  const tone = {
    low: pkt.bass / totalEnergy,
    mid: pkt.mid / totalEnergy,
    high: pkt.treble / totalEnergy,
  };

  if (pkt.beatSeq !== lastBeatSeq) {
    const firstSync = lastBeatSeq === 0;
    lastBeatSeq = pkt.beatSeq;
    if (!firstSync) {
      firedCounts.beats += 1;
      rotationSign = -rotationSign;
      if (lastBeatWallMs > 0) {
        const dt = (nowMs - lastBeatWallMs) / 1000;
        if (dt >= 0.25 && dt <= 1.2) {
          beatPeriod = beatPeriod * 0.75 + dt * 0.25;
        }
      }
      lastBeatWallMs = nowMs;
      lastBeat = {
        t: lyricTimeSec,
        kind: "beat",
        impact: Math.max(0.45, pkt.beatPulse),
        tone,
        rhythmic: true,
      };
      appendLiveBeatEvent(lastBeat);
      // Also push snare/hat drum hit for drum-driven visualizers
      const kind = pkt.treble > pkt.mid ? 2 : 1; // 1=SNARE, 2=HAT
      appendLiveDrumHit(lyricTimeSec, Math.max(0.4, pkt.beatPulse), kind);
    }
  }

  if (pkt.downbeatSeq !== lastDownbeatSeq) {
    const firstSync = lastDownbeatSeq === 0;
    lastDownbeatSeq = pkt.downbeatSeq;
    if (!firstSync) {
      firedCounts.downbeats += 1;
      rotationSign = -rotationSign;
      lastDownbeat = {
        t: lyricTimeSec,
        kind: "downbeat",
        impact: Math.max(0.6, pkt.downbeatPulse),
        tone,
        barPos: 0,
        rhythmic: true,
      };
      appendLiveBeatEvent(lastDownbeat);
      appendLiveDrumHit(lyricTimeSec, Math.max(0.65, pkt.downbeatPulse), 0); // 0=KICK
    }
  }

  if (pkt.vocalOnsetSeq !== lastVocalOnsetSeq) {
    const firstSync = lastVocalOnsetSeq === 0;
    lastVocalOnsetSeq = pkt.vocalOnsetSeq;
    if (!firstSync) {
      vocalOnsetTimes.push(lyricTimeSec);
      if (vocalOnsetTimes.length > MAX_VOCAL_ONSETS) {
        vocalOnsetTimes.shift();
      }
    }
  }
}

function appendLiveBeatEvent(ev: BeatFxEvent) {
  if (liveEvents.length > 0 && ev.t < liveEvents[liveEvents.length - 1].t - 1.0) {
    liveEvents.length = 0;
  }
  liveEvents.push(ev);
  if (liveEvents.length > MAX_LIVE_EVENTS) {
    liveEvents.shift();
  }
}

function appendLiveDrumHit(timeSec: number, strength: number, kind: number) {
  if (drumTimesBuf.length > 0 && timeSec < drumTimesBuf[drumTimesBuf.length - 1] - 1.0) {
    // Seeked backwards -> clear stale future hits
    drumTimesBuf.length = 0;
    drumStrengthsBuf.length = 0;
    drumKindsBuf.length = 0;
  }
  drumTimesBuf.push(timeSec);
  drumStrengthsBuf.push(Math.max(0.1, Math.min(1, strength)));
  drumKindsBuf.push(kind);
  if (drumTimesBuf.length > MAX_DRUM_HITS) {
    drumTimesBuf.shift();
    drumStrengthsBuf.shift();
    drumKindsBuf.shift();
  }
}

export function getLiveDrumHitsSnapshot() {
  if (!audioReactiveEnabled || drumTimesBuf.length === 0) return null;
  return {
    times: Float32Array.from(drumTimesBuf),
    strengths: Float32Array.from(drumStrengthsBuf),
    kinds: Uint8Array.from(drumKindsBuf),
  };
}

export function getLiveVocalSnapshot() {
  return { level: latestVocalLevel, onsets: vocalOnsetTimes };
}

// --- Folia beatFxLive public API surface ---

export const setBeatFxIntensities = (beat: number, downbeat: number) => {
  intensities.beat = beat;
  intensities.downbeat = downbeat;
};

export const getBeatFxIntensities = (): Readonly<{ beat: number; downbeat: number }> => intensities;

export const setBeatFxLiveEffects = (_strengths: Readonly<Record<string, number>>) => {};

export const getBeatEffectStrength = (id: string): number => {
  if (!audioReactiveEnabled || strengthScale <= 0) return 0;
  if (ALL_EFFECT_IDS.includes(id) || id.includes(":")) return strengthScale;
  return strengthScale;
};

export const isBeatEffectPlaying = (_id: string): boolean => audioReactiveEnabled && strengthScale > 0;

export const getBeatFxFiredCounts = (): Readonly<{ beats: number; downbeats: number }> => firedCounts;

export const beginBeatFxTrack = (key: string | null) => {
  resetFireflyBeatTrack(key);
};

export const isBeatFxReady = (): boolean => audioReactiveEnabled && currentTrackKey !== null;

export const isBeatFxHearing = (): boolean => hearing;

export const getBeatFxHeard = (): Readonly<{ key: string | null; time: number | null }> => ({
  key: currentTrackKey,
  time: currentHeardTime,
});

export const getBeatFxLastHeardTime = (_key: string | null): number => currentHeardTime ?? 0;

export const getBeatFxBeatPeriod = (): number => beatPeriod;

export const getBeatFxTrackScale = (): number => 1.0;

export const getBeatFxLastBeat = (): BeatFxEvent | null => lastBeat;

export const getBeatFxLastDownbeat = (): BeatFxEvent | null => lastDownbeat;

export const getBeatFxEvents = (): readonly BeatFxEvent[] => liveEvents;

export const getBeatFxRotationSign = (): number => rotationSign;
