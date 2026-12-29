export function clock(epochMs: number): string {
  const at = new Date(epochMs);
  const pad = (value: number) => String(value).padStart(2, '0');
  return `${pad(at.getHours())}:${pad(at.getMinutes())}`;
}

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

export function moment(epochMs: number, now: number): string {
  const at = new Date(epochMs);
  const today = new Date(now);
  if (at.toDateString() === today.toDateString()) {
    return clock(epochMs);
  }
  const day = `${at.getDate()} ${MONTHS[at.getMonth()]}`;
  const year = at.getFullYear() === today.getFullYear() ? '' : ` ${at.getFullYear()}`;
  return `${day}${year}, ${clock(epochMs)}`;
}

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

export function age(epochMs: number, now: number): string {
  const past = now - epochMs;
  if (past < MINUTE) {
    return 'now';
  }
  if (past < HOUR) {
    return `${Math.floor(past / MINUTE)}m`;
  }
  if (past < DAY) {
    return `${Math.floor(past / HOUR)}h`;
  }
  if (past < 7 * DAY) {
    return `${Math.floor(past / DAY)}d`;
  }
  const at = new Date(epochMs);
  const year = at.getFullYear() === new Date(now).getFullYear() ? '' : ` ${at.getFullYear()}`;
  return `${at.getDate()} ${MONTHS[at.getMonth()]}${year}`;
}

export function span(ms: number): string {
  const seconds = Math.max(0, Math.floor(ms / 1000));
  const minutes = Math.floor(seconds / 60);
  const hours = Math.floor(minutes / 60);
  if (hours > 0) {
    return `${hours}h ${minutes % 60}m`;
  }
  return minutes > 0 ? `${minutes}m ${seconds % 60}s` : `${seconds}s`;
}

export function took(ms: number): string {
  return span(ms).replace(/ 0[sm]$/, '');
}
