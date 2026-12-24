import type { PairingCodeProblem } from './offer';
import type { PairFailureKind } from './pair';

export type MessageKey = PairingCodeProblem | PairFailureKind;

const MESSAGES: Record<MessageKey, string> = {
  not_x100: 'Not an x100 code. Scan the desktop code.',
  incomplete: 'Code cut short. Copy all of it.',
  malformed: 'Code unreadable. Make a new one on the desktop.',
  expired: 'Code expired. Make a new one on the desktop.',
  refused: 'Code not accepted. Make a new one on the desktop.',
  fingerprint: 'Desktop does not match the code. Make a new one.',
  network: 'No connection to the desktop. Check the network.',
  keystore: 'Could not create a device key.',
  storage: 'Could not save the pairing. Try again.',
  failed: 'Pairing failed. Try again.',
};

export function messageFor(key: MessageKey): string {
  return MESSAGES[key];
}
