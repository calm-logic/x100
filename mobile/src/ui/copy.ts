import * as Clipboard from 'expo-clipboard';
import { useCallback } from 'react';
import { useToast } from './Toast';

export function useCopy(): (text: string) => void {
  const { say, fail } = useToast();
  return useCallback(
    (text: string) => {
      Clipboard.setStringAsync(text).then(
        () => say('Copied'),
        () => fail('Could not copy'),
      );
    },
    [say, fail],
  );
}
