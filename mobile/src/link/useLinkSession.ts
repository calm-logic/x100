import { base64 } from '@scure/base';
import { useEffect, useRef, useState } from 'react';
import { connectGateway } from '../gateway';
import { parseGateway } from '../pairing/offer';
import { deviceKeys } from '../platform/deviceKeys';
import type { Computer } from './computers';
import { LinkSession, type KnownProjects, type LinkSnapshot, type UnpairReason } from './session';

export function sessionFor({ record, paired }: Computer, lastKnown: KnownProjects | null): LinkSession {
  const { host, port } = parseGateway(record.gateway);
  return new LinkSession(
    { host, port, fingerprint256: record.fingerprint256 },
    {
      connect: connectGateway,
      sign: (message) => deviceKeys.sign(record.keyAlias, message),
      publicKey: base64.decode(record.publicKey),
      now: Date.now,
      keepsTrying: !paired,
      later: (run, ms) => {
        const timer = setTimeout(run, ms);
        return () => clearTimeout(timer);
      },
    },
    lastKnown,
  );
}

export function useClock(active: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) {
      return;
    }
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [active]);
  return now;
}

export function useLinkSession(computer: Computer, lastKnown: KnownProjects | null, onUnpaired: (reason: UnpairReason) => void) {
  const [session] = useState(() => sessionFor(computer, lastKnown));
  const [snapshot, setSnapshot] = useState<LinkSnapshot>(session.state);
  const unpairedRef = useRef(onUnpaired);
  useEffect(() => {
    unpairedRef.current = onUnpaired;
  });
  useEffect(() => {
    const stopListening = session.subscribe((next) => {
      setSnapshot(next);
      if (next.phase === 'auth_failed' && next.unpaired !== null) {
        unpairedRef.current(next.unpaired);
      }
    });
    session.start();
    return () => {
      stopListening();
      session.stop();
    };
  }, [session]);
  return { snapshot, session };
}
