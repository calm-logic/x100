import { previewParam } from './query';

const ALIASES = 'preview:keys';

function aliases(): string[] {
  return JSON.parse(window.localStorage.getItem(ALIASES) ?? '[]') as string[];
}

function saveAliases(next: string[]): void {
  window.localStorage.setItem(ALIASES, JSON.stringify(next));
}

function privateJwkKey(alias: string): string {
  return `preview:private:${alias}`;
}

function toBase64(bytes: ArrayBuffer | Uint8Array): string {
  return btoa(String.fromCharCode(...new Uint8Array(bytes)));
}

function fromBase64(text: string): Uint8Array<ArrayBuffer> {
  return new Uint8Array(Array.from(atob(text), (char) => char.charCodeAt(0)));
}

function derInteger(bytes: Uint8Array): Uint8Array {
  let start = 0;
  while (start < bytes.length - 1 && bytes[start] === 0) {
    start++;
  }
  const body = bytes.subarray(start);
  const padded = body[0] & 0x80 ? Uint8Array.from([0, ...body]) : body;
  return Uint8Array.from([0x02, padded.length, ...padded]);
}

function derFromRaw(raw: Uint8Array): Uint8Array {
  const r = derInteger(raw.subarray(0, 32));
  const s = derInteger(raw.subarray(32));
  return Uint8Array.from([0x30, r.length + s.length, ...r, ...s]);
}

export default {
  async createKey(alias: string) {
    const pair = await crypto.subtle.generateKey({ name: 'ECDSA', namedCurve: 'P-256' }, true, ['sign', 'verify']);
    const spki = await crypto.subtle.exportKey('spki', pair.publicKey);
    const jwk = await crypto.subtle.exportKey('jwk', pair.privateKey);
    window.localStorage.setItem(privateJwkKey(alias), JSON.stringify(jwk));
    saveAliases([...aliases().filter((name) => name !== alias), alias]);
    return { publicKey: toBase64(spki), hardware: previewParam('hardware', 'software') as 'hardware' | 'software' };
  },
  async hasKey(alias: string) {
    return aliases().includes(alias);
  },
  async deleteKey(alias: string) {
    window.localStorage.removeItem(privateJwkKey(alias));
    saveAliases(aliases().filter((name) => name !== alias));
  },
  async sign(alias: string, messageBase64: string) {
    const stored = window.localStorage.getItem(privateJwkKey(alias));
    if (stored === null) {
      throw new Error('no device key in the preview');
    }
    const key = await crypto.subtle.importKey('jwk', JSON.parse(stored), { name: 'ECDSA', namedCurve: 'P-256' }, false, ['sign']);
    const raw = await crypto.subtle.sign({ name: 'ECDSA', hash: 'SHA-256' }, key, fromBase64(messageBase64));
    return toBase64(derFromRaw(new Uint8Array(raw)));
  },
};
