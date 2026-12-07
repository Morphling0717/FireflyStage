// Lightweight Folium tuning modulation shim for Wave 2 (ready for Sprint 6 mod hooks).

const EMPTY_TUNINGS: Readonly<Record<string, number>> = Object.freeze({});

export const readFoliumTunings = (_target: string): Readonly<Record<string, number>> => EMPTY_TUNINGS;

export const useFoliumTunings = (_target: string): Readonly<Record<string, number>> => EMPTY_TUNINGS;
