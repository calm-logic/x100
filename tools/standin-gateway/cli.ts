import { createInterface } from 'node:readline';
import { encodePairingCode } from '../../src/pairing/offer';
import { startStandin, type Standin } from './server';

const DEFAULT_HOST = '127.0.0.1';
const DEFAULT_PORT = 8443;
const DAEMON_NAME = '[fixture] Stand-in desktop';
const DEFAULT_STATE = '.standin/state.json';

function flagValue(args: string[], flag: string, fallback: string): string {
  const index = args.indexOf(flag);
  if (index < 0) {
    return fallback;
  }
  const value = args[index + 1];
  if (value === undefined || value.startsWith('--')) {
    throw new Error(`${flag} needs a value`);
  }
  return value;
}

function printPairing(standin: Standin): void {
  const offer = standin.createPairing();
  const code = encodePairingCode({
    gateway: standin.url,
    fingerprint256: standin.fingerprint256,
    secret: offer.secret,
    expiresAt: offer.expires_at,
    daemonName: DAEMON_NAME,
  });
  console.log(`[fixture] pairing code: ${code}`);
  console.log(`[fixture] expires: ${new Date(offer.expires_at).toISOString()} (2 minutes, one use)`);
  console.log('press Enter for a new pairing secret, or type unpair to remove every paired device');
}

async function main(): Promise<void> {
  const args = process.argv.slice(2);
  const host = flagValue(args, '--host', DEFAULT_HOST);
  const port = Number(flagValue(args, '--port', String(DEFAULT_PORT)));
  const statePath = flagValue(args, '--state', DEFAULT_STATE);
  const standin = await startStandin({ host, port, now: () => Date.now(), statePath });
  console.log(`[fixture] state file: ${statePath} (certificate and paired devices kept across restarts)`);
  console.log('[fixture] x100 stand-in gateway. Not the daemon: fake projects only.');
  console.log(`[fixture] address: ${standin.url}`);
  console.log(`[fixture] certificate SHA-256: ${standin.fingerprint256}`);
  printPairing(standin);
  const lines = createInterface({ input: process.stdin });
  lines.on('line', (line) => {
    if (line.trim() === 'unpair') {
      console.log(`[fixture] unpaired ${standin.unpairAll()} device(s); open sessions closed`);
      return;
    }
    printPairing(standin);
  });
  const stop = () => {
    lines.close();
    void standin.close().then(() => process.exit(0));
  };
  process.on('SIGINT', stop);
  process.on('SIGTERM', stop);
}

main().catch((error: unknown) => {
  console.error(error instanceof Error ? error.message : error);
  process.exit(1);
});
