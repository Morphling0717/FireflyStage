import { create } from "zustand";
import {
  DEFAULT_CADENZA_TUNING,
  DEFAULT_CAPPELLA_TUNING,
  DEFAULT_CLADDAGH_TUNING,
  DEFAULT_CLASSIC_TUNING,
  DEFAULT_DIORAMA_TUNING,
  DEFAULT_FUME_TUNING,
  DEFAULT_LUMIERE_TUNING,
  DEFAULT_MONET_TUNING,
  DEFAULT_PARTITA_TUNING,
  DEFAULT_PENDOLO_TUNING,
  DEFAULT_SONNET_TUNING,
  DEFAULT_TEMPERA_TUNING,
  DEFAULT_TILT_TUNING,
  type LyricRenderQuality,
  type SmartBeatSettings,
  type VisualizerMode,
} from "../types";

export interface FireflyVisualizerSettingsState {
  visualizerMode: VisualizerMode;
  visualizerOpacity: number;
  visualizerFrameRate: number;
  effectTransparent: boolean;
  previewBackingScale: number;
  fontRevision: number;
  disableVisualizerGeometricBackground: boolean;
  lyricRenderQuality: LyricRenderQuality;
  smartBeat: SmartBeatSettings;
  classicTuning: typeof DEFAULT_CLASSIC_TUNING;
  cadenzaTuning: typeof DEFAULT_CADENZA_TUNING;
  partitaTuning: typeof DEFAULT_PARTITA_TUNING;
  fumeTuning: typeof DEFAULT_FUME_TUNING;
  tiltTuning: typeof DEFAULT_TILT_TUNING;
  claddaghTuning: typeof DEFAULT_CLADDAGH_TUNING;
  cappellaTuning: typeof DEFAULT_CAPPELLA_TUNING;
  monetTuning: typeof DEFAULT_MONET_TUNING;
  pendoloTuning: typeof DEFAULT_PENDOLO_TUNING;
  sonnetTuning: typeof DEFAULT_SONNET_TUNING;
  temperaTuning: typeof DEFAULT_TEMPERA_TUNING;
  lumiereTuning: typeof DEFAULT_LUMIERE_TUNING;
  dioramaTuning: typeof DEFAULT_DIORAMA_TUNING;
  handleSetMonetTuning: (patch: Partial<typeof DEFAULT_MONET_TUNING>) => void;
}

export const useVisualizerSettingsStore = create<FireflyVisualizerSettingsState>((set) => ({
  visualizerMode: "fume",
  visualizerOpacity: 1,
  visualizerFrameRate: 60,
  effectTransparent: true,
  previewBackingScale: 1,
  fontRevision: 0,
  disableVisualizerGeometricBackground: false,
  lyricRenderQuality: { scale: 1, antialias: "auto" },
  smartBeat: { mode: "on", effects: {} },
  classicTuning: DEFAULT_CLASSIC_TUNING,
  cadenzaTuning: DEFAULT_CADENZA_TUNING,
  partitaTuning: DEFAULT_PARTITA_TUNING,
  fumeTuning: DEFAULT_FUME_TUNING,
  tiltTuning: DEFAULT_TILT_TUNING,
  claddaghTuning: DEFAULT_CLADDAGH_TUNING,
  cappellaTuning: DEFAULT_CAPPELLA_TUNING,
  monetTuning: DEFAULT_MONET_TUNING,
  pendoloTuning: DEFAULT_PENDOLO_TUNING,
  sonnetTuning: DEFAULT_SONNET_TUNING,
  temperaTuning: DEFAULT_TEMPERA_TUNING,
  lumiereTuning: DEFAULT_LUMIERE_TUNING,
  dioramaTuning: DEFAULT_DIORAMA_TUNING,
  handleSetMonetTuning: (patch) =>
    set((s) => ({ monetTuning: { ...s.monetTuning, ...patch } })),
}));
