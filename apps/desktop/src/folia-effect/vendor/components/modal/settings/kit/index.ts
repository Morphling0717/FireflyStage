import type React from "react";

export type SettingsGroupDef = {
  id?: string;
  label?: string;
  children?: React.ReactNode;
};

const NullComp: React.FC<Record<string, unknown>> = () => null;
export const Button = NullComp;
export const Group = NullComp;
export const PictureGrid = NullComp;
export const Reveal = NullComp;
export const Row = NullComp;
export const Segmented = NullComp;
export const Select = NullComp;
export const TextField = NullComp;
