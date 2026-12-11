// Отчёт node:test для tests/run.mjs: каждая проверка — строка JSON: имя (с родителями через «›»), файл, время, итог
// (ok | fail | skip | todo), первая строка ошибки.
import path from 'node:path';

export default async function* collect(source) {
  const open = new Map();   // файл → имена идущих сейчас проверок по вложенности (события файлов приходят вперемешку)
  for await (const ev of source) {
    const d = ev.data;
    const o = d?.file !== undefined ? (open.get(d.file) || open.set(d.file, []).get(d.file)) : null;
    if (ev.type === 'test:start') { if (o) o[d.nesting] = d.name; continue; }
    if (ev.type !== 'test:pass' && ev.type !== 'test:fail') continue;
    const parents = o ? o.slice(0, d.nesting) : [];
    if (o) o.length = d.nesting;
    if (d.details?.type === 'suite') continue;   // describe(): его проверки считаются по одной
    const status = d.skip !== undefined && d.skip !== false ? 'skip' : d.todo !== undefined && d.todo !== false ? 'todo' : ev.type === 'test:pass' ? 'ok' : 'fail';
    const e = d.details?.error?.cause ?? d.details?.error;
    yield JSON.stringify({ name: [...parents, d.name].join(' › '), file: d.file ? path.relative(process.cwd(), d.file).replaceAll('\\', '/') : null,
      ms: Math.round(d.details?.duration_ms ?? 0), status,
      detail: status === 'fail' ? String(e?.message ?? e ?? '').split('\n').find(l => l.trim()) || 'упала' : null }) + '\n';
  }
}
