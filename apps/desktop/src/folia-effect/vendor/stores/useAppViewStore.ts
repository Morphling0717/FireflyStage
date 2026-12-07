// OBS surface view store shim: keeps desktop-only camera HUD bars hidden on OBS `/effect.html`.

export interface AppViewState {
  view: "obs" | "player" | "home";
}

const STATE: AppViewState = { view: "obs" };

export function useAppViewStore<T = AppViewState>(selector?: (state: AppViewState) => T): T {
  return selector ? selector(STATE) : (STATE as unknown as T);
}
