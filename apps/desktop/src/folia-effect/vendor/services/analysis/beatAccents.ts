export interface BeatAccents {
  impact: Float32Array | number[];
  low: Float32Array | number[];
  mid: Float32Array | number[];
  high: Float32Array | number[];
  rhythmic: Uint8Array | number[];
  pulse: Uint8Array | number[];
  trackScale: number;
}
