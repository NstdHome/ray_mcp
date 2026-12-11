// Общее для проверок: игра в памяти из копии репозитория игры, маленький клиент протокола, запуск процессов.
//
// Проверкам нужна копия игры (её нет в этом репозитории): папка eva/game. Где она — говорит RAY_GAME, иначе ищем
// игру вокруг этого репозитория (он — подмодуль игры: ray/ray_mcp) или ../ray/eva/game рядом с ним.
// Сервер игры в памяти: tools/mem-server.mjs (startMemServer).
// @uses ../../eva/game/tools/mem-server.mjs — игра в памяти (так отбор изменившихся проверок видит, что проверки идут по игре)
import fs from 'node:fs';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { fileURLToPath, pathToFileURL } from 'node:url';

export const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
export const NODE_TS = [process.execPath, '--experimental-strip-types', '--experimental-websocket', '--disable-warning=ExperimentalWarning'];
export const PYTHON = process.env.PYTHON || (process.platform === 'win32' ? 'python' : 'python3');

export function gameDir() {
  const tries = process.env.RAY_GAME ? [process.env.RAY_GAME] : [path.join(ROOT, '..', 'eva', 'game'), path.join(ROOT, '..', 'ray', 'eva', 'game')];
  return tries.map(d => path.resolve(d)).find(d => fs.existsSync(path.join(d, 'tools', 'mem-server.mjs'))) || null;
}

/** Игра в памяти на свободном порту: { wsUrl, game, close }. */
export async function startGame() {
  const dir = gameDir();
  if (!dir) throw new Error('нет копии игры: задайте RAY_GAME=…/eva/game');
  const { startMemServer } = await import(pathToFileURL(path.join(dir, 'tools', 'mem-server.mjs')).href);
  const s = await startMemServer(0);
  return { ...s, wsUrl: `ws://127.0.0.1:${s.port}/ws` };
}

/** Маленький клиент протокола (как в тестах игры): чтобы проверки не зависели от проверяемого кода. */
export class TinyClient {
  constructor(url) {
    this.url = url; this.objects = new Map(); this.pending = new Map(); this.events = []; this.nextCall = 1; this.schema = null;
  }
  async open() {
    this.ws = new WebSocket(this.url);
    this.ws.onmessage = e => this.receive(JSON.parse(e.data));
    await new Promise((resolve, reject) => { this.ws.onopen = resolve; this.ws.onerror = () => reject(new Error('нет связи: ' + this.url)); });
    await this.until(() => this.find('Lobby'));
    return this;
  }
  receive(p) {
    if (p[0] === 0) this.schema = p[1];
    else if (p[0] === 1) this.objects.set(p[1], { id: p[1], cls: this.schema[p[2]].name, classId: p[2], state: p[3] });
    else if (p[0] === 2) this.objects.delete(p[1]);
    else if (p[0] === 3) {
      const o = this.objects.get(p[1]); if (!o) return;
      const name = this.schema[o.classId].events[p[2]];
      if (name === 'changed') Object.assign(o.state, p[3]);
      this.events.push({ cls: o.cls, name, data: p[3] });
    } else if (p[0] === 5) {
      const r = this.pending.get(p[1]); if (!r) return;
      this.pending.delete(p[1]);
      p[2] ? r.resolve(p[3]) : r.reject(Object.assign(new Error(p[3].message), p[3]));
    }
  }
  find(cls) { return [...this.objects.values()].find(o => o.cls === cls) || null; }
  call(cls, method, args = {}) {
    const o = typeof cls === 'object' ? cls : this.find(cls);
    const idx = this.schema[o.classId].rpc.indexOf(method);
    const id = this.nextCall++;
    return new Promise((resolve, reject) => { this.pending.set(id, { resolve, reject }); this.ws.send(JSON.stringify([4, id, o.id, idx, args])); });
  }
  async until(pred, ms = 5000) {
    const t0 = Date.now();
    while (!pred()) { if (Date.now() - t0 > ms) throw new Error('не дождались'); await new Promise(r => setTimeout(r, 20)); }
  }
  close() { try { this.ws.close(); } catch { /* */ } }
}

/** Новый аккаунт игрока с pilots пилотами и ключом API: { player, key, pilots: [{id, name}] }. Игрок остаётся первым пилотом. */
export async function makeAccount(wsUrl, { pilots = 1, keyName = 'тест' } = {}) {
  const player = await new TinyClient(wsUrl).open();
  const r = await player.call('Lobby', 'register', {});
  for (let i = 1; i < pilots; i++) await player.call('Account', 'createPilot', {});
  const k = await player.call('Account', 'createKey', { name: keyName });
  await player.until(() => player.find('Account').state.pilots.length === pilots);
  return { player, key: k.key, pilots: player.find('Account').state.pilots.map(p => ({ id: p.id, name: p.name })), first: r.pilot };
}

/** Запустить процесс, собрать вывод; убить по таймауту. → { code, out, err, killed } */
export function run(cmd, args, { env = {}, timeout = 60_000, cwd = ROOT, input = null, echo = '' } = {}) {
  return new Promise(resolve => {
    const p = spawn(cmd, args, { cwd, env: { ...process.env, PYTHONIOENCODING: 'utf-8', PYTHONUTF8: '1', ...env }, stdio: ['pipe', 'pipe', 'pipe'] });
    let out = '', err = '', killed = false;
    p.stdout.setEncoding('utf8'); p.stderr.setEncoding('utf8');
    p.stdout.on('data', d => { out += d; if (echo) for (const l of d.split('\n')) if (l.trim()) console.log(echo + l); });
    p.stderr.on('data', d => { err += d; });
    const timer = setTimeout(() => { killed = true; p.kill(); }, timeout);
    if (input != null) p.stdin.end(input); else p.stdin.end();
    p.on('close', code => { clearTimeout(timer); resolve({ code, out, err, killed }); });
  });
}

/** Строка «СВОДКА {json}» из вывода бота. */
export function summaryOf(out) {
  const line = out.split(/\r?\n/).reverse().find(l => l.startsWith('СВОДКА '));
  return line ? JSON.parse(line.slice('СВОДКА '.length)) : null;
}

/** Сколько руды у пилота на сервере: в трюме и в ангарах станций. */
export function oreOf(game, pilotId) {
  const rec = game.store.get(pilotId);
  const isOre = it => it.type.startsWith('ore.');
  const sum = items => (items || []).filter(isOre).reduce((n, it) => n + it.qty, 0);
  const hangars = Object.values(rec.hangars || {}).reduce((n, items) => n + sum(items), 0);
  return { cargo: sum(rec.ship?.cargo), hangar: hangars, station: rec.station, inSpace: !rec.station };
}
