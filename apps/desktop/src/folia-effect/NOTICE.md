# Third-Party Attribution & Modification Notice (`folia-effect`)

This directory (`apps/desktop/src/folia-effect/`) ports and adapts the browser-side
kinetic-typography lyric visualizer engine from **Folia**:

- **Upstream Repository**: https://github.com/chthollyphile/folia-major
- **Upstream Commit**: `ea0d2bc` (2026-12-06)
- **Upstream License**: GNU Affero General Public License v3.0 (AGPL-3.0)

## Summary of Modifications for FireflyStage (`v0.5.0`)
1. Extracted only the pure browser-side `visualizer/` and `backgrounds/` rendering pipeline
   and minimal color/text-layout utilities (zero Electron, zero Node.js, zero offline AI models).
2. Replaced Folia's desktop-app Zustand stores, i18n runtime, mod framework, and offline
   beat-analysis services with lightweight browser shims in `shims/`.
3. Connected `ObsWebSourceApp` / `VisualizerRenderer` via `adapter/fireflyEffectAdapter.ts`
   to FireflyStage's pure-Rust backend (`/ws`, `/ws/spectrum`, `/proxy/image`), enabling
   live real-time 5-band audio energies and spectral-flux beat/vocal pulse reactivity in OBS.

## Nested Third-Party Assets
- `vendor/visualizer/nebbia/nebbiaRaindrop.png`: MIT License, Copyright (c) 2021 SardineFish
  (see adjacent `nebbiaRaindrop.LICENSE.txt`).

In accordance with GNU AGPL-3.0, FireflyStage (`v0.5.0+`) is distributed under the
GNU Affero General Public License v3.0 (see repository root `LICENSE`).
