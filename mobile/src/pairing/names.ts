import { NAME_MAX_UNITS } from './offer';

export function limitName(text: string): string {
  let units = 0;
  let out = '';
  for (const symbol of text.trim()) {
    if (units + symbol.length > NAME_MAX_UNITS) {
      break;
    }
    units += symbol.length;
    out += symbol;
  }
  return out;
}
