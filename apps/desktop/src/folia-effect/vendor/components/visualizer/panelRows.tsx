import type React from "react";

const NullComp: React.FC<Record<string, unknown>> = () => null;
export const SliderRow = NullComp;
export const ToggleRow = NullComp;
export const times = (v: number) => `${v}x`;
export const percent = (v: number) => `${Math.round(v * 100)}%`;
