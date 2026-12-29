export type Syntax = {
  keyword: string;
  string: string;
  number: string;
  title: string;
  type: string;
  comment: string;
  attribute: string;
};

export type Palette = {
  bg: string;
  raised: string;
  sheet: string;
  line: string;
  pressed: string;
  selected: string;
  text: string;
  body: string;
  muted: string;
  dim: string;
  primary: string;
  onPrimary: string;
  mine: string;
  live: string;
  ask: string;
  error: string;
  link: string;
  addedBg: string;
  removedBg: string;
  scrim: string;
  syntax: Syntax;
};

export const dark: Palette = {
  bg: '#0e0e10',
  raised: '#1c1c1e',
  sheet: '#161618',
  line: '#ffffff1f',
  pressed: '#ffffff14',
  selected: '#ffffff1f',
  text: '#ffffff',
  body: '#d6d6da',
  muted: '#bcbcc4',
  dim: '#a6a6ae',
  primary: '#ffffff',
  onPrimary: '#0e0e10',
  mine: '#2c2c30',
  live: '#2fd27a',
  ask: '#d4bf7b',
  error: '#ff6b62',
  link: '#58a6ff',
  addedBg: '#12301f',
  removedBg: '#3a1a1a',
  scrim: '#000000a0',
  syntax: {
    keyword: '#ff9d8f',
    string: '#a5d6ff',
    number: '#8fc7ff',
    title: '#d9b8ff',
    type: '#ffc58a',
    comment: '#9a9aa4',
    attribute: '#9fdcae',
  },
};

export const light: Palette = {
  bg: '#ffffff',
  raised: '#f1f1f3',
  sheet: '#ffffff',
  line: '#0000001c',
  pressed: '#0000000f',
  selected: '#00000014',
  text: '#0e0e10',
  body: '#2b2b30',
  muted: '#4f4f58',
  dim: '#62626c',
  primary: '#0e0e10',
  onPrimary: '#ffffff',
  mine: '#e9e9ec',
  live: '#0f7a43',
  ask: '#7d5e08',
  error: '#b8261f',
  link: '#0860c9',
  addedBg: '#dff5e6',
  removedBg: '#fde6e4',
  scrim: '#00000066',
  syntax: {
    keyword: '#b3261e',
    string: '#0b4f9e',
    number: '#0b57b0',
    title: '#6a34b8',
    type: '#8a4a00',
    comment: '#5c5c66',
    attribute: '#1a6b35',
  },
};
