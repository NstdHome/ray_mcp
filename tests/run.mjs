// Все проверки — только через этот запуск (npm test): у проверок сверху «import './guard.mjs'» (у Python — та же
// проверка в начале файла), без него ни одна не идёт. Запуск собирает каждую проверку с её временем и категорией и, если
// рядом репозиторий игры с инструментами статистики (eva/tools/devstat), пишет весь прогон в статистику разработки.
//   npm test                          все (без копии игры проверки с игрой пропускаются)
//   npm test -- flight mcp            только эти: ключи (ws, flight, mcp, agent, lang, e2e) или файлы
//   npm test -- --category=fast       по категории, что проверка пишет у себя сверху (@category): fast, server, e2e
//   npm test -- --changed             только те, до которых дошло изменение с их последнего зелёного прогона
//                                     (нужен репозиторий игры рядом: отбор — eva/tools/devstat/select.mjs)
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { ROOT, PYTHON, NODE_TS, gameDir } from './lib.mjs';

const STEPS = [
  { key: 'ws', file: 'tests/test_ws.py', name: 'Клиент WebSocket (Python)', kind: 'py' },
  { key: 'flight', file: 'tests/flight.test.mjs', name: 'Полёт до бита: TypeScript, Python и игра', kind: 'test' },
  { key: 'mcp', file: 'tests/mcp.test.mjs', name: 'MCP-сервер', kind: 'test' },
  { key: 'agent', file: 'tests/agent.test.mjs', name: 'ИИ-агент (поддельный API)', kind: 'test' },
  { key: 'lang', file: 'tests/lang.test.mjs', name: 'Язык сообщений: словари, ?lang=', kind: 'test', ts: true },
  { key: 'e2e', file: 'tests/e2e.mjs', name: 'Сквозная: оба шахтёра', kind: 'script' },
];

// инструменты статистики игры: рядом (этот репозиторий — подмодуль игры: ray/ray_mcp) или у копии игры (RAY_GAME)
const DS = [path.join(ROOT, '..', 'eva', 'tools', 'devstat'), gameDir() && path.join(gameDir(), '..', 'tools', 'devstat')]
  .filter(Boolean).find(d => fs.existsSync(path.join(d, 'select.mjs')));
const sel = DS ? await import(pathToFileURL(path.join(DS, 'select.mjs')).href) : null;

const args = process.argv.slice(2), want = [];
let categories = null, changed = false;
for (const a of args) {
  if (a === '--changed') changed = true;
  else if (a.startsWith('--category=')) categories = a.slice(11).split(',').map(s => s.trim()).filter(Boolean);
  else if (a.startsWith('--')) { console.error('не знаю ' + a); process.exit(2); }
  else want.push(a);
}
const catOf = file => {
  if (sel) return sel.categoryOf(file);
  const m = /@category\s+([\w-]+)/.exec(fs.readFileSync(file, 'utf8').slice(0, 4000));
  return m ? m[1] : null;
};
try { if (categories && sel) categories = sel.parseCategories(categories.join(',')); } catch (e) { console.error(e.message); process.exit(2); }
if (changed && !sel) { console.error('--changed: отбор изменившегося — только рядом с репозиторием игры (eva/tools/devstat)'); process.exit(2); }

// выбор: названные (ключ или файл), затем категория и изменения
let steps = STEPS.map(s => ({ ...s, abs: path.join(ROOT, s.file) }));
if (want.length) {
  const bad = want.filter(w => !steps.some(s => s.key === w || s.file === w || path.resolve(w) === s.abs));
  if (bad.length) { console.error('нет проверок: ' + bad.join(', ') + ' (есть: ' + STEPS.map(s => s.key).join(', ') + ')'); process.exit(2); }
  steps = steps.filter(s => want.some(w => s.key === w || s.file === w || path.resolve(w) === s.abs));
}
let prints = {}, select = { mode: want.length ? 'files' : 'all', categories };
if (sel) {
  const items = sel.testItems(steps.map(s => s.abs));
  const res = sel.choose(items, { categories, changed, base: changed ? sel.loadFresh() : null });
  if (changed || categories) console.log('отбор: ' + sel.choiceLine(res, { changed, categories }));
  const ids = new Set(res.run.map(i => i.id));
  for (const s of steps) s.id = sel.rel(s.abs), s.cat = items.find(i => i.id === s.id).cat;
  prints = Object.fromEntries(res.run.map(i => [i.id, i.prints]));
  select = { mode: changed ? 'changed' : categories ? 'part' : select.mode, categories, picked: res.run.length, of: STEPS.length,
    changed: [...new Set(res.run.flatMap(i => i.why || []))].slice(0, 40), fresh: res.run.filter(i => i.why === null).length };
  steps = steps.filter(s => ids.has(s.id));
} else {
  for (const s of steps) s.cat = catOf(s.abs);
  if (categories) steps = steps.filter(s => categories.includes(s.cat));
}
if (!steps.length) { if (!changed) console.log('нечего запускать'); process.exit(0); }

if (!gameDir()) console.log('Внимание: нет копии игры (RAY_GAME) — проверки с игрой будут пропущены.\n');
const env = { ...process.env, DEVSTAT_RUN: 'tests', PYTHONIOENCODING: 'utf-8', PYTHONUTF8: '1' };
const spawnStep = (cmd, argv) => new Promise(resolve => {
  const p = spawn(cmd, argv, { cwd: ROOT, stdio: 'inherit', env });
  p.on('close', code => resolve(code ?? 1));
  p.on('error', e => { console.log('не запустился: ' + e.message); resolve(-1); });
});
const readRows = f => { try { return fs.readFileSync(f, 'utf8').split('\n').filter(Boolean).map(l => JSON.parse(l)); } catch { return []; } };

const started = Date.now(), results = [], rows = [];
for (const s of steps) {
  console.log(`\n=== ${s.name} ===`);
  const t0 = Date.now(), out = path.join(os.tmpdir(), `ray_mcp-${s.key}-${process.pid}.jsonl`);
  fs.rmSync(out, { force: true });
  let code;
  if (s.kind === 'py') code = await spawnStep(PYTHON, ['tests/pyrun.py', out]);
  else if (s.kind === 'test') {
    code = await spawnStep(process.execPath, [...(s.ts ? NODE_TS.slice(1) : []), '--test', '--test-reporter=spec', '--test-reporter-destination=stdout',
      '--test-reporter=./tests/collect.mjs', `--test-reporter-destination=${out}`, s.file]);
  } else code = await spawnStep(process.execPath, [s.file]);
  const ms = Date.now() - t0;
  let got = readRows(out);
  fs.rmSync(out, { force: true });
  // сквозная — одна проверка; упавший до первой проверки файл — тоже строка, с его именем
  if (s.kind === 'script' || (!got.length && code !== 0)) got = [{ name: s.name, file: s.file, ms, status: code === 0 ? 'ok' : 'fail', detail: code === 0 ? null : 'вышла с кодом ' + code }];
  for (const r of got) rows.push({ ...r, file: r.file || s.file, cat: s.cat });
  results.push({ ...s, ok: code === 0 && !got.some(r => r.status === 'fail'), secs: Math.round(ms / 1000), rows: got });
}

console.log('\n=== Итог ===');
for (const r of results) console.log(`${r.ok ? 'OK    ' : 'ПРОВАЛ'} ${r.name} (${r.secs} с)`);
const n = st => rows.filter(r => r.status === st).length, ok = results.every(r => r.ok);
console.log(`проверок: ${n('ok')} прошли, ${n('fail')} упали, ${n('skip') + n('todo')} пропущены`);

if (sel) {
  // зелёные файлы (все проверки прошли, хоть одна — прошла): их охват как был — последний зелёный
  const green = {};
  for (const r of results) if (r.ok && r.rows.some(x => x.status === 'ok') && prints[r.id]) green[r.id] = prints[r.id];
  try { sel.markPassed(green); } catch {}
  const { record, said } = await import(pathToFileURL(path.join(DS, 'store.mjs')).href);
  const res = await record({ kind: 'test', name: 'ray_mcp', started, ms: Date.now() - started, status: ok ? 'ok' : 'fail',
    part: select.mode !== 'all', pass: n('ok'), fail: n('fail'), skip: n('skip') + n('todo'), steps: rows,
    cmd: ['npm test', ...(args.length ? ['--', ...args] : [])].join(' '),
    meta: { runner: 'ray_mcp tests/run.mjs', node: process.version, select } }, { cwd: ROOT });
  console.log(said(res));
} else console.log('статистика: нет репозитория игры рядом — прогон не записан');
process.exit(ok ? 0 : 1);
