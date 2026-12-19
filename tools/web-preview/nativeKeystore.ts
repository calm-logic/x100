import { previewParam } from './query';

const KEYS = 'preview:keys';

function aliases(): string[] {
  return JSON.parse(window.localStorage.getItem(KEYS) ?? '[]') as string[];
}

function save(next: string[]): void {
  window.localStorage.setItem(KEYS, JSON.stringify(next));
}

function base64(bytes: ArrayBuffer): string {
  return btoa(String.fromCharCode(...new Uint8Array(bytes)));
}

export default {
  async createKey(alias: string) {
    const pair = await crypto.subtle.generateKey({ name: 'ECDSA', namedCurve: 'P-256' }, true, ['sign', 'verify']);
    const spki = await crypto.subtle.exportKey('spki', pair.publicKey);
    save([...aliases().filter((name) => name !== alias), alias]);
    return { publicKey: base64(spki), hardware: previewParam('hardware', 'software') as 'hardware' | 'software' };
  },
  async hasKey(alias: string) {
    return aliases().includes(alias);
  },
  async deleteKey(alias: string) {
    save(aliases().filter((name) => name !== alias));
  },
};
