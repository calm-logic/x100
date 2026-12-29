import { memo, useMemo } from 'react';
import { Text } from 'react-native';
import { useTheme } from '../theme/ThemeProvider';
import { highlight, type Piece } from './highlight';

export function Pieces({ pieces }: { pieces: Piece[] }) {
  const { color } = useTheme();
  return pieces.map((piece, index) => (
    <Text key={index} style={piece.kind === null ? null : { color: color.syntax[piece.kind] }}>
      {piece.text}
    </Text>
  ));
}

export const CodeText = memo(function CodeText({ code, language }: { code: string; language: string | null }) {
  const { text, color } = useTheme();
  const lines = useMemo(() => highlight(code, language), [code, language]);
  return (
    <Text selectable style={[text.code, { color: color.body }]}>
      {lines.map((pieces, index) => (
        <Text key={index}>
          <Pieces pieces={pieces} />
          {index === lines.length - 1 ? '' : '\n'}
        </Text>
      ))}
    </Text>
  );
});
