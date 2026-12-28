export type Provider = 'claude' | 'openai' | 'antigravity';

const NAMES: [RegExp, Provider][] = [
  [/^claude-/, 'claude'],
  [/^(gpt-|o1|o3|o4|codex)/, 'openai'],
  [/^gemini-/, 'antigravity'],
];

export function providerOf(model: string | null): Provider | null {
  const name = model?.toLowerCase() ?? '';
  return NAMES.find(([pattern]) => pattern.test(name))?.[1] ?? null;
}

const WORDS: Record<string, string> = { gpt: 'GPT' };

function word(part: string): string {
  return WORDS[part] ?? part.charAt(0).toUpperCase() + part.slice(1);
}

export function modelName(model: string): string {
  const parts = model.replace(/^claude-/, '').replace(/-\d{8}$/, '').split('-');
  const named = parts.reduce<string[]>((held, part) => {
    const last = held.at(-1);
    if (last !== undefined && /^\d+$/.test(last) && /^\d+$/.test(part)) {
      return [...held.slice(0, -1), `${last}.${part}`];
    }
    return [...held, word(part)];
  }, []);
  return named.join(' ').replace(/^GPT /, 'GPT-');
}
