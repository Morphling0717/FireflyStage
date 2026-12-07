import React from "react";

const noop = () => {};

export const usePlayerChrome = (_sharedProps?: unknown) => ({
  pointer: {
    move: noop as (event: MouseEvent | React.MouseEvent) => void,
    leave: noop,
    down: noop as (event: PointerEvent | React.PointerEvent) => void,
    cancel: noop,
  },
  backButton: null as React.ReactNode,
});
