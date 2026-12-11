// Язык сообщений: словари lang/*.json (одинаковые ключи и параметры, совпадают со словарями игры), клиенты TypeScript и
// Python просят язык в адресе (?lang=) и получают ошибки и уведомления с ключом, параметрами и словами на этом языке.
//   npm test -- lang
// @uses ../lang ../python/ray_mcp ../ts/src — словари и клиенты, что проверка запускает
// @category server
import './guard.mjs';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { spawn, spawnSync } from 'node:child_process';
import { pathToFileURL } from 'node:url';
import { ROOT, PYTHON, gameDir, startGame } from './lib.mjs';

const read = l => JSON.parse(fs.readFileSync(path.join(ROOT, 'lang', l + '.json'), 'utf8'));
const placeholders = s => [...new Set([...s.matchAll(/\{(\w+)(?::\w+(?::[^}]*)?)?\}/g)].map(m => m[1]))].sort();
const GAME = gameDir();

test('словари: в ru и en одни и те же ключи и параметры', () => {
  const ru = read('ru'), en = read('en');
  assert.deepEqual(Object.keys(en).sort(), Object.keys(ru).sort());
  for (const k of Object.keys(ru)) assert.deepEqual(placeholders(en[k]), placeholders(ru[k]), k);
  assert.ok(Object.keys(ru).length > 100);
});

test('словари — те же, что в игре (иначе: node tools/lang-json.mjs <ray_mcp>/lang в папке игры)', { skip: !GAME && 'нет копии игры' }, async () => {
  const i18n = await import(pathToFileURL(path.join(GAME, 'shared', 'i18n.js')).href);
  for (const l of i18n.LANGS) assert.deepEqual(read(l), i18n.DICT[l], l);
});

test('клиент TypeScript: ?lang=en — ошибка и уведомление по-английски, с ключом', { skip: !GAME && 'нет копии игры' }, async () => {
  const { RayClient, RayError, withLang } = await import(pathToFileURL(path.join(ROOT, 'ts', 'src', 'client.ts')).href);
  assert.equal(withLang('ws://h/ws', 'en'), 'ws://h/ws?lang=en');
  assert.equal(withLang('ws://h/ws?x=1', 'en'), 'ws://h/ws?x=1&lang=en');
  assert.equal(withLang('ws://h/ws?lang=ru', 'en'), 'ws://h/ws?lang=ru', 'язык из адреса остаётся');
  const g = await startGame();
  try {
    const c = await RayClient.connect(g.wsUrl, { lang: 'en' });
    assert.equal(c.info.lang, 'en');
    const e = await c.call('Lobby', 'loginKey', { key: 'ray_nope' }).catch(x => x);
    assert.ok(e instanceof RayError);
    assert.deepEqual([e.code, e.key, e.message], ['bad_key', 'login.bad_key', 'The API key did not fit']);
    // a pilot: a notice comes with its key, args and the words
    const r = await c.call('Lobby', 'register', { race: 'earth' });
    assert.ok(r.pilot?.id);
    await c.call('Station', 'undock');
    await c.until(() => c.me, { timeout: 15000 });
    await c.call('Ship', 'warpTo', { target: 'yarilo.b1' });
    await c.until(() => c.notices.some(n => n.key === 'notice.warp_to'), { timeout: 30000 });
    const n = c.notices.find(x => x.key === 'notice.warp_to');
    assert.match(n.text, /^Warp: /);
    assert.equal(typeof n.args.to, 'string');
    // the language changed on the way
    assert.deepEqual(await c.call('Lobby', 'setLang', { lang: 'ru' }), { lang: 'ru' });
    const e2 = await c.call('Ship', 'lock', { target: 'nope' }).catch(x => x);
    assert.deepEqual([e2.key, e2.message], ['target.none', 'Цель не найдена']);
    await c.close();
  } finally { await g.close(); }
});

test('клиент Python: lang="en" — ошибка с ключом и по-английски', { skip: !GAME && 'нет копии игры' }, async () => {
  if (spawnSync(PYTHON, ['-c', 'pass']).error) return;   // нет Python — нечего проверять
  const g = await startGame();
  try {
    const code = `
import asyncio, json, sys
sys.path.insert(0, 'python')
from ray_mcp.client import RayClient, RayError, with_lang
async def main():
    c = await RayClient.connect(sys.argv[1], lang='en')
    out = {'lang': (c.info or {}).get('lang'), 'url': c.url,
           'keep': with_lang('ws://h/ws?lang=ru', 'en'), 'add': with_lang('ws://h/ws?x=1', 'en')}
    try:
        await c.call('Lobby', 'loginKey', {'key': 'ray_nope'})
    except RayError as e:
        out.update(code=e.code, key=e.key, message=e.message)
    print(json.dumps(out))
    await c.close()
asyncio.run(main())
`;
    const p = await new Promise(resolve => {
      const ch = spawn(PYTHON, ['-c', code, g.wsUrl], { cwd: ROOT, env: { ...process.env, PYTHONUTF8: '1', PYTHONIOENCODING: 'utf-8' } });
      let out = '', err = ''; ch.stdout.on('data', d => { out += d; }); ch.stderr.on('data', d => { err += d; });
      ch.on('close', status => resolve({ status, out, err }));
    });
    assert.equal(p.status, 0, p.err);
    const r = JSON.parse(p.out.trim().split('\n').pop());
    assert.deepEqual(r, { lang: 'en', url: g.wsUrl + '?lang=en', keep: 'ws://h/ws?lang=ru', add: 'ws://h/ws?x=1&lang=en',
      code: 'bad_key', key: 'login.bad_key', message: 'The API key did not fit' });
  } finally { await g.close(); }
});
