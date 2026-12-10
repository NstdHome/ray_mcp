// Мелочи для вывода: время в логе, расстояния и объёмы по-русски.

const AU = 149_597_870_700;

/** Лог с временем: «12:03:07 Варп к поясу…». out — куда писать строку (по умолчанию stdout). */
export function makeLog(prefix = '', out: (line: string) => void = line => console.log(line)): (msg: string) => void {
  return msg => out(new Date().toLocaleTimeString('ru-RU', { hour12: false }) + ' ' + prefix + msg);
}

const num = (x: number, digits = 0) => x.toLocaleString('ru-RU', { maximumFractionDigits: digits, minimumFractionDigits: 0 });

/** Расстояние по-человечески: «850 м», «12,4 км», «415 377 км», «1,25 а.е.». */
export function distText(m: number): string {
  if (!Number.isFinite(m)) return '—';
  if (m < 1000) return num(Math.round(m)) + ' м';
  if (m < 100_000) return num(m / 1000, 1) + ' км';
  if (m < 0.05 * AU) return num(Math.round(m / 1000)) + ' км';
  return num(m / AU, 2) + ' а.е.';
}

/** Объём: «120,5 м³». */
export const volText = (v: number) => num(v, 1) + ' м³';

/** Доля в процентах: «27 %». */
export const pctText = (x: number) => num(Math.round(x * 100)) + ' %';

/** Разбор аргументов командной строки: --once, --max-seconds 120, --full=0.5 → { once: true, 'max-seconds': '120', full: '0.5' }. */
export function parseArgs(argv: string[]): Record<string, string | boolean> {
  const out: Record<string, string | boolean> = {};
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (!a.startsWith('--')) continue;
    const eq = a.indexOf('=');
    if (eq > 0) { out[a.slice(2, eq)] = a.slice(eq + 1); continue; }
    const next = argv[i + 1];
    if (next !== undefined && !next.startsWith('--')) { out[a.slice(2)] = next; i++; } else out[a.slice(2)] = true;
  }
  return out;
}
