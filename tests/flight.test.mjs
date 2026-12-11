// Полёт до бита: ядро игры (ts/flight — копии файлов игры) и его перевод на Python (python/ray_mcp/flight.py) должны
// давать одни и те же числа. Node строит последовательность тиков — корабли на орбитах, сближения, «держать дистанцию»,
// полёт в точку, разгон, варпы, новые приказы посреди тика — и летит по ней своим Mirror; Python летит по тем же тикам,
// пришедшим через JSON, как с сервера. Сравниваются контрольные суммы после каждого тика, места и скорости до бита
// и e^x на 40 000 аргументах.
//   npm test -- flight
// @category fast
import './guard.mjs';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { ROOT, PYTHON, run } from './lib.mjs';
import { flightDiff, findGame } from '../tools/sync-flight.mjs';
import { exp } from '../ts/flight/detmath.js';
import { setRules, warpPlan, newNav, Nav, add, scale, norm, AU } from '../ts/flight/motion.js';
import { Mirror } from '../ts/flight/mirror.js';

const RULES = { grid: 250_000, warpMin: 150_000, warpAlign: 0.75, warpCone: 5, warpExit: 100, warpBrake: 0.5, approach: 50 };

// случайные числа одинаковые от запуска к запуску
let seed = 20261210;
const rnd = () => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 2 ** 32);
const pick = a => a[Math.floor(rnd() * a.length)];
const vec = r => [(rnd() * 2 - 1) * r, (rnd() * 2 - 1) * r, (rnd() * 2 - 1) * r];

function scenario() {
  setRules(RULES);
  const base = [4.2e11, -1.3e9, 7.7e10];   // далеко от начала координат: большие числа, как в настоящей системе
  const system = { id: 'test', name: 'Проба', security: 1, region: 'r', celestials: [
    { id: 'st1', kind: 'station', name: 'Станция', pos: add(base, [0, 0, 0]), radius: 3000 },
    { id: 'b1', kind: 'belt', name: 'Пояс', pos: add(base, [3e9, 0, -2e9]), radius: 0 },
  ] };
  const rocks = Array.from({ length: 6 }, (_, i) => ({ id: 'a' + i, kind: 'asteroid', type: 'ore.x', name: 'Камень ' + i,
    pos: add(base, vec(40_000)), radius: 200 + Math.round(rnd() * 900), qty: 5000, seed: i, belt: 'b1' }));
  const ships = Array.from({ length: 24 }, (_, i) => ({ id: 's' + i, kind: 'ship', name: 'Пилот ' + i, hull: 'h', radius: 40 + rnd() * 160,
    tau: 2 + rnd() * 9, pos: add(base, vec(60_000)), vel: vec(150), vmax: 120 + rnd() * 300, nav: newNav() }));
  const targets = [...rocks.map(r => r.id), ...ships.map(s => s.id), 'st1'];
  const order = (s, time) => {
    const m = pick([Nav.ORBIT, Nav.ORBIT, Nav.APPROACH, Nav.KEEP, Nav.GOTO, Nav.ALIGN, Nav.ALIGN, Nav.STOP, Nav.WARP]);
    const tgt = pick(targets.filter(t => t !== s.id));
    if (m === Nav.ORBIT) return newNav(m, { target: tgt, range: Math.round(rnd() * 8000), speed: pick([1, 1, 0.5, 0.25]) });
    if (m === Nav.APPROACH) return newNav(m, { target: tgt });
    if (m === Nav.KEEP) return newNav(m, { target: tgt, range: Math.round(rnd() * 20_000) });
    if (m === Nav.GOTO) return newNav(m, { point: add(s.pos, vec(30_000)) });
    if (m === Nav.ALIGN) return rnd() < 0.5 ? newNav(m, { dir: norm(vec(1)) }) : newNav(m, { target: tgt });
    if (m === Nav.WARP) {
      const to = add(s.pos, scale(norm(vec(1)), pick([2e5, 3e6, 8e8, 0.3 * AU])));
      return newNav(m, { warp: warpPlan(s.pos, to, time + Math.floor(rnd() * 10) / 10, { speed: 3 + rnd() * 3, accel: 1 + rnd() * 2, v0: Math.hypot(...s.vel), vmax: s.vmax, tau: s.tau }) });
    }
    return newNav();
  };
  for (const s of ships) s.nav = order(s, 1000);

  // тики: первый — весь вид (reset), дальше — повороты курса (mv) в случайные подшаги, иногда — новая скорость
  const views = [{ tick: 1000, time: 1000, view: { reset: 1, add: JSON.parse(JSON.stringify([...rocks, ...ships])) } }];
  // Mirror хранит присланные объекты и меняет их в полёте: ему — копия, в файл — тики как пришли с «сервера»
  const copy = v => JSON.parse(JSON.stringify(v));
  const node = new Mirror();
  node.setSystem(system); node.self = 's0';
  node.apply(1000, 1000, copy(views[0].view));
  const sums = [node.sum()];
  for (let t = 1001; t <= 1240; t++) {
    const mv = [];
    for (const s of node.ships()) if (rnd() < 0.08) {
      const at = pick([0, 0, 0, Math.floor(rnd() * 11)]);
      mv.push([s.id, at, order(s, t - 1 + at / 10), rnd() < 0.2 ? 80 + rnd() * 400 : s.vmax, s.tau]);
    }
    const view = mv.length ? { mv: copy(mv) } : {};
    node.apply(t, t, copy(view));
    views.push({ tick: t, time: t, view });
    sums.push(node.sum());
  }
  const end = node.ships().map(s => ({ id: s.id, pos: s.pos, vel: s.vel }));
  return { rules: RULES, system, views, sums, end, lost: node.lost };
}

function expCases() {
  const args = [];
  for (let i = 0; i < 40_000; i++) {
    const r = rnd();
    args.push(r < 0.3 ? (rnd() * 2 - 1) * 0.5 : r < 0.6 ? (rnd() * 2 - 1) * 20 : r < 0.9 ? -rnd() * 50 : (rnd() * 2 - 1) * 745);
  }
  args.push(0, 1, -1, 1e-30, -1e-30, 709.7, -745.1, 0.34657359027997264, 1.0397207708399179);
  const dv = new DataView(new ArrayBuffer(8));
  const bits = args.map(x => { dv.setFloat64(0, exp(x)); return dv.getBigUint64(0).toString(16).padStart(16, '0'); });
  return { args, bits };
}

test('ядро полёта в ts/flight — копии файлов игры', { skip: !findGame() && 'нет копии игры (RAY_GAME)' }, () => {
  assert.deepEqual(flightDiff(), [], 'файлы ts/flight отличаются от игры: node tools/sync-flight.mjs');
});

test('Python летит так же, как игра, до бита', async () => {
  const sc = scenario();
  assert.equal(sc.lost, false, 'сам Node не терял нить');
  const ex = expCases();
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ray-flight-'));
  const file = path.join(dir, 'flight.json');
  fs.writeFileSync(file, JSON.stringify({ ...sc, exp: ex }));
  try {
    const r = await run(PYTHON, [path.join(ROOT, 'tests', 'flight_check.py'), file], { timeout: 180_000 });
    const line = r.out.split(/\r?\n/).find(l => l.startsWith('ИТОГ '));
    assert.ok(line, 'Python ответил строкой ИТОГ\n' + r.out.slice(-2000) + r.err.slice(-2000));
    const res = JSON.parse(line.slice(5));
    console.log(`тиков ${res.ticks}, кораблей ${res.ships}; суммы разошлись ${res.sumMismatch}, места разошлись ${res.endMismatch}, `
      + `e^x разошлось ${res.expMismatch} из ${res.expTotal}`);
    assert.equal(res.lost, false, 'Python не терял нить');
    assert.equal(res.sumMismatch, 0, 'суммы на каждом тике — как у Node' + (res.firstSum ? ': первая на тике ' + res.firstSum : ''));
    assert.equal(res.endMismatch, 0, 'места и скорости в конце — те же биты');
    assert.equal(res.expMismatch, 0, 'e^x — те же биты' + (res.firstExp ? ': ' + res.firstExp : ''));
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
