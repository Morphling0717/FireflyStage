import type { TemperaLayerImage } from "../types";

export interface StoredTemperaLayerImage {
  id: string;
  name: string;
  mimeType: string;
  blob: Blob;
  thumbnail?: Blob;
}

export const getTemperaLayerImage = async (_id: string): Promise<StoredTemperaLayerImage | null> => null;

export const loadTemperaLayerImageThumbnails = async (
  _placements: Pick<TemperaLayerImage, "id">[],
): Promise<Map<string, Blob>> => new Map();

export const loadTemperaLayerImageBlobs = async (
  _placements: Pick<TemperaLayerImage, "id">[],
): Promise<Map<string, Blob>> => new Map();
