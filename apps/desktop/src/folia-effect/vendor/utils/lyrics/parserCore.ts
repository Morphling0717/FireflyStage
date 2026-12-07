import type { Line } from "../../types";

export const isInterludeLine = (line: Pick<Line, "fullText" | "words"> | null | undefined): boolean => {
  if (!line) return false;
  const text = (line.fullText ?? "").trim();
  if (!text) return true;
  return /^[…\.·•\-—~\s]+$/.test(text);
};
