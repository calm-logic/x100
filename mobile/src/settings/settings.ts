export const APPEARANCES = ['system', 'dark', 'light'] as const;
export const TEXT_SIZES = ['small', 'standard', 'large', 'largest'] as const;

export type Appearance = (typeof APPEARANCES)[number];
export type TextSize = (typeof TEXT_SIZES)[number];
export type Settings = {
  appearance: Appearance;
  textSize: TextSize;
  wrapCode: boolean;
  haptics: boolean;
  notify: boolean;
};

export const TEXT_SCALE: Record<TextSize, number> = { small: 0.9, standard: 1, large: 1.12, largest: 1.28 };

export const DEFAULTS: Settings = { appearance: 'system', textSize: 'standard', wrapCode: false, haptics: true, notify: false };

function oneOf<T extends string>(allowed: readonly T[], value: unknown, otherwise: T): T {
  return allowed.find((known) => known === value) ?? otherwise;
}

function flag(value: unknown, otherwise: boolean): boolean {
  return typeof value === 'boolean' ? value : otherwise;
}

export function readSettings(value: unknown): Settings {
  const kept = typeof value === 'object' && value !== null ? (value as Record<string, unknown>) : {};
  return {
    appearance: oneOf(APPEARANCES, kept.appearance, DEFAULTS.appearance),
    textSize: oneOf(TEXT_SIZES, kept.textSize, DEFAULTS.textSize),
    wrapCode: flag(kept.wrapCode, DEFAULTS.wrapCode),
    haptics: flag(kept.haptics, DEFAULTS.haptics),
    notify: flag(kept.notify, DEFAULTS.notify),
  };
}
