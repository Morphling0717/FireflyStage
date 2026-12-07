// Zero-dependency Chinese i18n shim for ported Folia visualizers in FireflyStage.
// Eliminates i18next + 5 locale bundles while keeping full Chinese labels.

const ZH_DICT: Record<string, string> = {
  "ui.visualizerClassic": "流光",
  "ui.visualizerCadenza": "心象",
  "ui.visualizerPartita": "云阶",
  "ui.visualizerFume": "浮名",
  "ui.visualizerTilt": "倾诉",
  "ui.visualizerCladdagh": "回环",
  "ui.visualizerMonet": "莫奈",
  "ui.visualizerPendolo": "时计",
  "ui.visualizerCappella": "群唱",
  "ui.visualizerStill": "静止",
  "ui.visualizerSonnet": "商籁",
  "ui.visualizerTempera": "凝彩",
  "ui.visualizerLumiere": "绘光",
  "ui.visualizerHanabi": "花火",
  "ui.visualizerMachi": "町景",
  "ui.visualizerMetaphor": "隐喻",
  "ui.visualizerNebbia": "雾笺",
  "ui.visualizerDiorama": "镜台",
  "ui.noLyrics": "纯音乐，请欣赏",
  "ui.instrumental": "纯音乐",
  "ui.unknownArtist": "未知歌手",
  "ui.unknownSong": "等待点歌",
  "ui.loading": "加载中...",
  "ui.waitingForMusic": "",
  "ui.noTrack": "无音轨",
  "ui.reset": "重置",
  "ui.default": "默认",
  "ui.back": "返回",
  "ui.backToHome": "返回首页",
  "ui.cancel": "取消",
  "ui.close": "关闭",
  "ui.visualizerRandom": "随机",
  "notifications.uploadEmojiFirst": "请先上传表情包",
  "player.noLyrics": "纯音乐，请欣赏",
  "player.instrumental": "纯音乐，请欣赏",
  "player.back": "返回",
  "common.reset": "重置",
};

export function translate(key: string, defaultValueOrOptions?: string | Record<string, unknown>): string {
  if (Object.prototype.hasOwnProperty.call(ZH_DICT, key)) {
    return ZH_DICT[key];
  }
  if (typeof defaultValueOrOptions === "string") return defaultValueOrOptions;
  if (defaultValueOrOptions && typeof defaultValueOrOptions.defaultValue === "string") {
    return defaultValueOrOptions.defaultValue;
  }
  return key;
}

export const i18n = {
  language: "zh-CN",
  resolvedLanguage: "zh-CN",
  t: translate,
  changeLanguage: async () => translate,
  exists: (key: string) => key in ZH_DICT,
};

export function useTranslation() {
  return {
    t: translate,
    i18n,
    ready: true,
  };
}

export const Trans: React.FC<{ children?: React.ReactNode; i18nKey?: string }> = ({ children, i18nKey }) => {
  return (children ?? (i18nKey ? translate(i18nKey) : null)) as React.ReactElement | null;
};

export default i18n;
