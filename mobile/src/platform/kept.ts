import AsyncStorage from '@react-native-async-storage/async-storage';

const PREFIX = 'x100.';

export async function recall<T>(key: string, read: (value: unknown) => T | null): Promise<T | null> {
  const text = await AsyncStorage.getItem(PREFIX + key).catch(() => null);
  if (text === null) {
    return null;
  }
  try {
    return read(JSON.parse(text));
  } catch {
    return null;
  }
}

export function keep(key: string, value: unknown): void {
  AsyncStorage.setItem(PREFIX + key, JSON.stringify(value)).catch(() => undefined);
}

export function drop(key: string): void {
  AsyncStorage.removeItem(PREFIX + key).catch(() => undefined);
}

export async function dropAll(prefix: string): Promise<void> {
  const keys = await AsyncStorage.getAllKeys();
  await AsyncStorage.multiRemove(keys.filter((key) => key.startsWith(PREFIX + prefix)));
}
