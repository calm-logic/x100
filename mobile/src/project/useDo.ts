import { useRef, useState } from 'react';
import { toGatewayError } from '../gateway/errors';
import type { MethodName, Params, Result } from '../gateway/protocol';
import { useLink } from '../link/LinkProvider';
import { useToast } from '../ui/Toast';

const DO_TIMEOUT_MS = 60_000;
const LONG_TIMEOUT_MS = 180_000;
const NOT_CONFIRMED = 'The desktop did not confirm it.';
const OFFLINE = 'Not connected.';

type LongCall = { onUnconfirmed: () => void };

export function useDo() {
  const { client, refresh, during } = useLink();
  const { say, fail } = useToast();
  const [busy, setBusy] = useState(false);
  const asked = useRef(false);

  async function run<M extends MethodName>(method: M, params: Params<M>, done: string | null, long?: LongCall): Promise<Result<M> | null> {
    if (asked.current) {
      return null;
    }
    if (client === null) {
      fail(OFFLINE);
      return null;
    }
    asked.current = true;
    setBusy(true);
    try {
      const asking = client.call(method, params, long === undefined ? DO_TIMEOUT_MS : LONG_TIMEOUT_MS);
      const answer = (await (long === undefined ? asking : during(asking))) as Result<M>;
      if (done !== null) {
        say(done);
      }
      void refresh();
      return answer;
    } catch (error) {
      const { kind, message } = toGatewayError(error, 'protocol');
      fail(kind === 'rpc' ? message : NOT_CONFIRMED);
      if (kind !== 'rpc') {
        long?.onUnconfirmed();
      }
      return null;
    } finally {
      asked.current = false;
      setBusy(false);
    }
  }

  return { run, busy, ready: client !== null };
}
