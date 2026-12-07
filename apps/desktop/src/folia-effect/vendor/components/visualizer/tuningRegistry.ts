import type {
  CappellaTuning,
  CadenzaTuning,
  ClassicTuning,
  CladdaghTuning,
  DioramaTuning,
  FumeTuning,
  LumiereTuning,
  MonetTuning,
  PartitaTuning,
  PendoloTuning,
  SonnetTuning,
  TemperaTuning,
  TiltTuning,
  VisualizerMode,
} from "../../types";
import type { VisualizerSharedProps } from "./definition";
import type { VisualizerTuningAdapter } from "./tuningDefinition";

export interface VisualizerTuningMap {
  classic: ClassicTuning;
  cadenza: CadenzaTuning;
  partita: PartitaTuning;
  fume: FumeTuning;
  claddagh: CladdaghTuning;
  cappella: CappellaTuning;
  tilt: TiltTuning;
  diorama: DioramaTuning;
  monet: MonetTuning;
  pendolo: PendoloTuning;
  sonnet: SonnetTuning;
  tempera: TemperaTuning;
  lumiere: LumiereTuning;
}

export type VisualizerTuningBundle = Partial<VisualizerTuningMap> & Record<string, unknown>;

interface VisualizerTuningModule {
  default: VisualizerTuningAdapter;
}

const tuningModules = import.meta.glob<VisualizerTuningModule>("./*/tuning.ts", { eager: true });
const adaptersByMode = new Map<string, VisualizerTuningAdapter>();

for (const mod of Object.values(tuningModules)) {
  if (mod?.default?.mode) {
    adaptersByMode.set(mod.default.mode, mod.default);
  }
}

export const applyVisualizerTuning = (
  mode: VisualizerMode,
  props: VisualizerSharedProps,
  bundle?: VisualizerTuningBundle,
): VisualizerSharedProps => {
  const adapter = adaptersByMode.get(mode);
  const rawTuning = (bundle as Record<string, unknown> | undefined)?.[mode];
  const mergedTuning =
    adapter && adapter.defaults && rawTuning && typeof rawTuning === "object"
      ? { ...(adapter.defaults as Record<string, unknown>), ...(rawTuning as Record<string, unknown>) }
      : rawTuning ?? adapter?.defaults;
  const withBundle =
    bundle && props.visualizerTunings !== bundle ? { ...props, visualizerTunings: bundle } : props;
  return adapter?.apply && mergedTuning ? adapter.apply(withBundle, mergedTuning) : withBundle;
};

export const getVisualizerTuningModes = (): string[] => [...adaptersByMode.keys()];
export const getVisualizerTuning = (mode: string): VisualizerTuningAdapter | undefined =>
  adaptersByMode.get(mode);

export const collectVisualizerTunings = (
  settings: Record<string, unknown>,
): VisualizerTuningBundle => {
  const bundle: VisualizerTuningBundle = {};
  adaptersByMode.forEach((adapter) => {
    const value = settings[adapter.settingsKey];
    if (value !== undefined) {
      bundle[adapter.mode] = value;
    }
  });
  return bundle;
};
