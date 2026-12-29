const MOST_PIXELS = 4_000_000;
const LONGEST_SIDE = 8_000;
const PART_CHARS = 60_000;

export const PHOTO_TYPE = 'image/jpeg';

export type Size = { width: number; height: number };
export type ImagePart = { offset: number; data: string };

export function fitted({ width, height }: Size): Size {
  const scale = Math.min(1, Math.sqrt(MOST_PIXELS / (width * height)), LONGEST_SIDE / Math.max(width, height));
  return { width: Math.max(1, Math.floor(width * scale)), height: Math.max(1, Math.floor(height * scale)) };
}

export function bytesIn(base64: string): number {
  return (base64.length / 4) * 3 - (base64.match(/=+$/)?.[0].length ?? 0);
}

export function partsOf(base64: string): ImagePart[] {
  const count = Math.ceil(base64.length / PART_CHARS);
  return Array.from({ length: count }, (_, index) => ({
    offset: (index * PART_CHARS * 3) / 4,
    data: base64.slice(index * PART_CHARS, (index + 1) * PART_CHARS),
  }));
}

export function sentName(name: string | null | undefined, taken: number): string {
  const stem = (name ?? '').replace(/\.[^.]*$/, '').replace(/[^\p{L}\p{N} _-]/gu, '').trim().slice(0, 80);
  return `${stem === '' ? `photo-${taken}` : stem}.jpg`;
}
