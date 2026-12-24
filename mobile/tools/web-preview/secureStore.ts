export async function getItemAsync(name: string): Promise<string | null> {
  return window.localStorage.getItem(`secure:${name}`);
}

export async function setItemAsync(name: string, value: string): Promise<void> {
  window.localStorage.setItem(`secure:${name}`, value);
}

export async function deleteItemAsync(name: string): Promise<void> {
  window.localStorage.removeItem(`secure:${name}`);
}
