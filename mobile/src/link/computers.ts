import { isRecord } from '../format/values';
import type { ComputerInfo } from '../gateway/protocol';
import { parseGateway } from '../pairing/offer';
import type { DeviceRecord } from '../pairing/store';

export type Computer = { id: string; name: string; record: DeviceRecord; paired: boolean };
export type Linked = { name: string; gateway: string; fingerprint256: string };

function dials(gateway: string): boolean {
  try {
    parseGateway(gateway);
    return true;
  } catch {
    return false;
  }
}

export function readLinked(value: unknown): Linked[] | null {
  if (!Array.isArray(value)) {
    return null;
  }
  return value.flatMap((entry) =>
    isRecord(entry) && typeof entry.name === 'string' && typeof entry.gateway === 'string' && typeof entry.fingerprint256 === 'string'
      ? [{ name: entry.name, gateway: entry.gateway, fingerprint256: entry.fingerprint256 }]
      : [],
  );
}

export function linkedFrom(computers: ComputerInfo[]): Linked[] {
  return computers.map(({ name, gateway, fingerprint }) => ({ name, gateway, fingerprint256: fingerprint }));
}

export function sameLinked(a: Linked[], b: Linked[]): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

export function computersOf(record: DeviceRecord, linked: Linked[]): Computer[] {
  const seen = new Set([record.fingerprint256]);
  const others = linked.flatMap(({ name, gateway, fingerprint256 }): Computer[] => {
    if (seen.has(fingerprint256) || !dials(gateway)) {
      return [];
    }
    seen.add(fingerprint256);
    return [{ id: fingerprint256, name, record: { ...record, gateway, fingerprint256, daemonName: name }, paired: false }];
  });
  return [{ id: record.fingerprint256, name: record.daemonName, record, paired: true }, ...others];
}
