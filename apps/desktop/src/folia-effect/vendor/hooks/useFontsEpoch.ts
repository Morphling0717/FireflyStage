import { useEffect, useState } from "react";

let cachedEpoch = 0;

export const useFontsEpoch = (): number => {
  const [epoch, setEpoch] = useState(cachedEpoch);
  useEffect(() => {
    const fonts = typeof document !== "undefined" ? document.fonts : undefined;
    if (!fonts) return;
    let active = true;
    const bump = () => {
      cachedEpoch += 1;
      if (active) setEpoch(cachedEpoch);
    };
    void fonts.ready.then(bump);
    fonts.addEventListener?.("loadingdone", bump);
    return () => {
      active = false;
      fonts.removeEventListener?.("loadingdone", bump);
    };
  }, []);
  return epoch;
};
