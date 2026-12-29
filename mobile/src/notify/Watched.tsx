import { useEffect } from 'react';
import { AppState } from 'react-native';
import { useLink } from '../link/LinkProvider';
import { useWaiting } from '../project/reads';
import { seenNow } from './news';
import { keepSeen } from './seen';

export function Watched() {
  const { projects, current } = useLink().snapshot;
  const { value } = useWaiting();
  useEffect(() => {
    if (AppState.currentState === 'active' && current && projects !== null && value !== null) {
      keepSeen(seenNow(value, projects));
    }
  }, [current, projects, value]);
  return null;
}
