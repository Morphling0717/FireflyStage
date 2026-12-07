import { create } from "zustand";
import type { CappellaAvatarImage, CappellaEmojiImage, MonetBackgroundImage, MonetPortraitImage } from "../types";

interface VisualizerAssetState {
  monetBackgroundImage: MonetBackgroundImage | null;
  monetPortraitImage: MonetPortraitImage | null;
  cappellaCustomEmojiImages: CappellaEmojiImage[];
  cappellaCustomAvatarImages: CappellaAvatarImage[];
  storedCappellaEmojiPack: CappellaEmojiImage[];
  storedCappellaAvatarPack: CappellaAvatarImage[];
  storedMonetPortrait: MonetPortraitImage | null;
}

export const useVisualizerAssetStore = create<VisualizerAssetState>(() => ({
  monetBackgroundImage: null,
  monetPortraitImage: null,
  cappellaCustomEmojiImages: [],
  cappellaCustomAvatarImages: [],
  storedCappellaEmojiPack: [],
  storedCappellaAvatarPack: [],
  storedMonetPortrait: null,
}));
