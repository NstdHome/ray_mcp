// Сквозная проверка: игра в памяти + оба шахтёра (TypeScript и Python) одновременно, каждый — один рейс.
// Нужна копия игры (её нет в этом репозитории): RAY_GAME=…/eva/game или ../ray/eva/game рядом.
//
//   npm test -- e2e            (около полутора минут; предел — 4 минуты на бота)
//
// Проверяет: бот вошёл по ключу, отстыковался, захватил астероид, накопал руду, вернулся и выгрузил её в ангар —
// по сводке бота и по данным сервера; игрок (другое соединение с тем же пилотом) видел приказы бота.
// @category e2e
import './guard.mjs';
import assert from 'node:assert/strict';
import { gameDir, startGame, makeAccount, run, summaryOf, oreOf, NODE_TS, PYTHON } from './lib.mjs';

if (!gameDir()) {
  console.log('Пропуск: нет копии игры. Задайте RAY_GAME=путь/к/eva/game');
  process.exit(0);
}

const LIMIT_S = 240;
const t0 = Date.now();
const g = await startGame();
const acc = await makeAccount(g.wsUrl, { pilots: 2, keyName: 'e2e' });
console.log(`Игра: ${g.wsUrl}; пилоты: ${acc.pilots.map(p => p.name).join(', ')}`);
const env = { RAY_URL: g.wsUrl, RAY_KEY: acc.key, RAY_PILOT: '' };
const args = ['--once', '--full', '0.15', '--max-seconds', String(LIMIT_S)];

const bots = [
  { name: 'TS', pilot: acc.pilots[0], cmd: NODE_TS[0], args: [...NODE_TS.slice(1), 'ts/examples/miner.ts', '--pilot', acc.pilots[0].name, ...args] },
  { name: 'PY', pilot: acc.pilots[1], cmd: PYTHON, args: ['python/examples/miner.py', '--pilot', acc.pilots[1].name, ...args] },
];

let failed = 0;
try {
  const results = await Promise.all(bots.map(async b => {
    const s0 = Date.now();
    const r = await run(b.cmd, b.args, { env, timeout: (LIMIT_S + 30) * 1000, echo: `  ${b.name} | ` });
    return { ...b, r, secs: Math.round((Date.now() - s0) / 1000) };
  }));
  for (const { name, pilot, r, secs } of results) {
    const s = summaryOf(r.out);
    const server = oreOf(g.game, pilot.id);
    console.log(`\n${name}: код ${r.code}, ${secs} с; СВОДКА ${JSON.stringify(s)}; сервер: ${JSON.stringify(server)}`);
    try {
      assert.equal(r.killed, false, 'бот уложился во время');
      assert.equal(r.code, 0, 'код выхода 0' + (r.err ? '\n' + r.err : ''));
      assert.ok(s, 'есть строка СВОДКА');
      assert.equal(s.pilot, pilot.name);
      assert.ok(s.undocked >= 1, 'отстыковался');
      assert.ok(s.locked >= 1, 'захватил астероид');
      assert.ok(s.mined > 0, 'накопал руду');
      assert.ok(s.unloaded > 0, 'выгрузил руду');
      assert.equal(s.reason, 'рейс сделан');
      assert.ok(s.sums > 0, 'полёт сверялся с сервером');
      assert.equal(s.lost, 0, 'полёт бота ни разу не разошёлся с сервером');
      assert.equal(server.hangar, s.unloaded, 'в ангаре на сервере столько руды, сколько бот выгрузил');
      assert.equal(server.inSpace, false, 'корабль на станции');
      console.log(`${name}: OK`);
    } catch (e) {
      failed++;
      console.log(`${name}: ПРОВАЛ — ${e.message}`);
      if (!r.out.includes('СВОДКА')) console.log(r.out.slice(-3000) + r.err.slice(-3000));
    }
  }
  const acted = acc.player.events.filter(e => e.name === 'acted' && e.data.by === 'e2e');
  const methods = [...new Set(acted.map(e => `${e.data.cls}.${e.data.method}`))];
  console.log(`\nИгрок (пилот ${acc.pilots[0].name}) видел приказов бота: ${acted.length} — ${methods.join(', ')}`);
  try {
    for (const m of ['Station.undock', 'Ship.warpTo', 'Ship.lock', 'Module.activate', 'Ship.dock', 'Inventory.move'])
      assert.ok(methods.includes(m), 'игрок видел ' + m);
  } catch (e) { failed++; console.log('ПРОВАЛ — ' + e.message); }
} finally {
  acc.player.close();
  await g.close();
}
console.log(`\n${failed ? 'ПРОВАЛ' : 'OK'}: сквозная проверка за ${Math.round((Date.now() - t0) / 1000)} с`);
process.exit(failed ? 1 : 0);
