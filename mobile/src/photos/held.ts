const MOST_HELD = 40;

const held = new Map<string, string>();

export function holdPicture(file: string, uri: string): void {
  held.delete(file);
  held.set(file, uri);
  const [oldest] = held.keys();
  if (held.size > MOST_HELD) {
    held.delete(oldest);
  }
}

export function heldPicture(file: string): string | null {
  return held.get(file) ?? null;
}
