import { useCallback, useEffect, useRef, useState } from 'react';
import type { GatewayClient } from '../gateway/client';
import { WaitingLoader, type WaitingState } from './loader';

export function useWaiting(client: GatewayClient | null, listedAt: number | null) {
  const [state, setState] = useState<WaitingState>({ entries: null, problem: null });
  const loader = useRef<WaitingLoader | null>(null);
  loader.current ??= new WaitingLoader(setState);
  const reload = useCallback(() => void loader.current?.load(client), [client]);
  useEffect(() => {
    reload();
    return () => loader.current?.drop();
  }, [reload, listedAt]);
  return { ...state, reload };
}
