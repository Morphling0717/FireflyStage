import {
  Activity,
  AudioLines,
  Bird,
  Clock,
  Cloud,
  CloudMoon,
  CloudRain,
  Compass,
  Crown,
  Disc,
  Disc2,
  Disc3,
  Droplet,
  Droplets,
  Feather,
  Flame,
  Flower,
  Flower2,
  Headphones,
  Heart,
  Hourglass,
  Leaf,
  Moon,
  MoonStar,
  Mountain,
  Music,
  Music2,
  Music3,
  Music4,
  Orbit,
  Radio,
  Rainbow,
  Shell,
  Snowflake,
  Sparkle,
  Sparkles,
  Star,
  Sun,
  Sunrise,
  Sunset,
  Trees,
  Umbrella,
  Waves,
  Wind,
  Zap,
  type IconNode,
  type LucideIcon,
} from "lucide-react";

export type LucideIconStatus = "loading" | "ready" | "missing";

const STATIC_ICONS: Record<string, LucideIcon> = {
  Activity,
  AudioLines,
  Bird,
  Clock,
  Cloud,
  CloudMoon,
  CloudRain,
  Compass,
  Crown,
  Disc,
  Disc2,
  Disc3,
  Droplet,
  Droplets,
  Feather,
  Flame,
  Flower,
  Flower2,
  Headphones,
  Heart,
  Hourglass,
  Leaf,
  Moon,
  MoonStar,
  Mountain,
  Music,
  Music2,
  Music3,
  Music4,
  Orbit,
  Radio,
  Rainbow,
  Shell,
  Snowflake,
  Sparkle,
  Sparkles,
  Star,
  Sun,
  Sunrise,
  Sunset,
  Trees,
  Umbrella,
  Waves,
  Wind,
  Zap,
};

const LOWER_TO_KEY = new Map<string, string>(
  Object.keys(STATIC_ICONS).map((k) => [k.toLowerCase(), k]),
);

const toPascalCase = (key: string) =>
  key.replace(/(?:^|-)(\w)/g, (_, char: string) => char.toUpperCase());

export const lucideExportName = (iconName: string): string => toPascalCase(iconName.trim());

function lookupKey(name: string | null | undefined): string | null {
  const raw = (name ?? "").trim();
  if (!raw) return null;
  if (raw in STATIC_ICONS) return raw;
  const pascal = toPascalCase(raw);
  if (pascal in STATIC_ICONS) return pascal;
  return LOWER_TO_KEY.get(raw.toLowerCase()) ?? LOWER_TO_KEY.get(pascal.toLowerCase()) ?? null;
}

export const loadLucideIcons = async (_names: readonly unknown[] | undefined): Promise<void> => {};

export const hasLucideIcon = async (name: string): Promise<boolean> => lookupKey(name) !== null;

export const resolveLucideIcon = (name: string | null | undefined): LucideIcon | null => {
  const k = lookupKey(name);
  return k ? STATIC_ICONS[k] : null;
};

export const resolveLucideIconNode = (name: string | null | undefined): IconNode | null => {
  const icon = resolveLucideIcon(name) as unknown as {
    render?: (props: object, ref: null) => unknown;
  } | null;
  if (!icon || typeof icon.render !== "function") return null;
  try {
    const element = icon.render({}, null) as {
      props?: { iconNode?: unknown; icon?: { node?: unknown } };
    } | null;
    const node = element?.props?.iconNode ?? element?.props?.icon?.node;
    return Array.isArray(node) ? (node as IconNode) : null;
  } catch {
    return null;
  }
};

export const getLucideIconStatus = (name: string | null | undefined): LucideIconStatus =>
  lookupKey(name) ? "ready" : "missing";

export const resolveLucideIconNames = (names: readonly string[] | undefined): string[] => {
  if (!names) return [];
  const out: string[] = [];
  for (const n of names) {
    const k = lookupKey(n);
    if (k && !out.includes(k)) out.push(k);
  }
  return out;
};

export const subscribeLucideIcons = (_listener: () => void) => () => {};
export const getLucideIconRevision = () => 1;
