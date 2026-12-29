import { useEffect } from 'react';
import { BackHandler } from 'react-native';

export function useBackButton(onBack: (() => void) | null): void {
  useEffect(() => {
    if (onBack === null) {
      return;
    }
    const back = BackHandler.addEventListener('hardwareBackPress', () => {
      onBack();
      return true;
    });
    return () => back.remove();
  }, [onBack]);
}
