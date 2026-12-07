export interface CappellaPackActions {
  onUploadEmojis?: (files: File[]) => Promise<void>;
  onClearEmojis?: () => Promise<void>;
  onUploadAvatars?: (files: File[]) => Promise<void>;
  onClearAvatars?: () => Promise<void>;
}

export const cappellaPackActions = (): CappellaPackActions => ({});
