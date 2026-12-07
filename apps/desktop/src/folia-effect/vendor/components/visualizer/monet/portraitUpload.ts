export interface MonetPortraitActions {
  onUpload?: (files: File[]) => Promise<{ ok: boolean; error?: string }>;
  onClear?: () => Promise<void> | void;
  isLoading?: boolean;
}

export const monetPortraitActions = (): MonetPortraitActions => ({});
