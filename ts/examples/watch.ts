// Наблюдатель: войти тем же ключом в того же пилота и печатать, что с ним происходит — приказы ботов (событие 'acted'),
// сообщения игры, выход в космос и причаливание, захваты, модули, трюм; раз в 10 с — где корабль и куда летит.
// Сам ничего не приказывает. Удобно рядом с шахтёром: видно то же, что видит игрок в браузере.
//
//   RAY_URL=… RAY_KEY=ray_… node --experimental-strip-types --experimental-websocket ts/examples/watch.ts --pilot Имя
//
// Ключи: --pilot ИМЯ (или RAY_PILOT), --every 10 (как часто печатать положение, 0 — не печатать), --max-seconds N.
import { RayClient, RayError, sleep, env, surface, DEFAULT_URL } from '../src/client.ts';
import { Err, Nav, NAV_NAMES } from '../src/protocol.ts';
import type { Link, ModuleState, InventoryState } from '../src/protocol.ts';
import type { RemoteObject } from '../src/client.ts';
import { makeLog, distText, volText, parseArgs } from '../src/format.ts';

const args = parseArgs(process.argv.slice(2));
const URL = String(args.url || env('RAY_URL') || DEFAULT_URL);
const KEY = env('RAY_KEY');
const PILOT = typeof args.pilot === 'string' ? args.pilot : env('RAY_PILOT');
const EVERY = args.every !== undefined ? Number(args.every) : 10;
const MAX_S = Number(args['max-seconds']) || 0;
const log = makeLog();

const linksText = (links: Link[]) => links.map(l => (l.kind === 'bot' ? 'бот «' + l.name + '»' : 'игрок')).join(', ') || 'никого';
const argsText = (a: Record<string, unknown>) => Object.entries(a || {}).map(([k, v]) => k + '=' + JSON.stringify(v)).join(', ');

function watch(c: RayClient): void {
  const mods = new Map<number, string>();
  const modText = (m: RemoteObject<ModuleState>) => {
    const s = m.state;
    return s.active ? (s.stopping ? 'выключается' : 'работает' + (s.target ? ' по ' + s.target : '')) : 'выключен';
  };
  for (const m of c.modules) mods.set(m.id, modText(m));

  c.on('acted', d => log(`Бот «${d.by}» приказал: ${d.cls}.${d.method}(${argsText(d.args)})`));
  c.on('notice', (text: string) => log('Игра: ' + text));
  c.on('event', (obj: RemoteObject, name: string, data: any) => {
    if (name !== 'changed' || !data) return;
    switch (obj.cls) {
      case 'Pilot':
        if ('inSpace' in data) log(data.inSpace ? 'Пилот вышел в космос' : 'Пилот на станции');
        if ('links' in data) log('Пилотом сейчас управляют: ' + linksText(data.links));
        break;
      case 'Ship':
        if ('targets' in data) {
          const t = (data.targets as Array<{ id: string; locked: boolean }>).map(x => x.id + (x.locked ? ' (захвачена)' : ' (захватывается)'));
          log('Цели: ' + (t.join(', ') || 'нет'));
        }
        break;
      case 'Module': {
        const m = obj as RemoteObject<ModuleState>, now = modText(m);
        if (mods.get(m.id) !== now) log(`Модуль «${c.typeName(m.state.type)}»: ${now}`);
        mods.set(m.id, now);
        break;
      }
      case 'Inventory': {
        const inv = obj as RemoteObject<InventoryState>;
        const items = inv.state.items.map(it => c.typeName(it.type) + ' × ' + it.qty.toLocaleString('ru-RU')).join(', ') || 'пусто';
        log(`${inv.state.kind === 'cargo' ? 'Трюм' : 'Ангар'}: ${volText(c.volumeOf(inv))} — ${items}`);
        break;
      }
    }
  });
}

function where(c: RayClient): string {
  if (c.docked) return 'на станции «' + c.station?.state.name + '»';
  const me = c.me;
  if (!me) return 'в космосе';
  const nav = NAV_NAMES[me.nav?.mode ?? 0] + (me.nav?.target ? ' → ' + me.nav.target : '');
  if (me.nav?.mode === Nav.WARP) return 'в варпе' + (me.nav.target ? ' → «' + (c.thing(me.nav.target)?.name || me.nav.target) + '»' : '');
  const near = c.celestials.filter(x => x.kind !== 'star').map(x => ({ x, d: surface(me, x) })).sort((a, b) => a.d - b.d)[0];
  return `у «${near?.x.name}» (${distText(near?.d ?? Infinity)}); ${nav}, ${Math.round(Math.hypot(...me.vel))} м/с; астероидов рядом: ${c.asteroids().length}`;
}

async function main(): Promise<number> {
  if (!KEY) { log('Нет ключа API: задайте RAY_KEY'); return 2; }
  const end = MAX_S ? Date.now() + MAX_S * 1000 : Infinity;
  let backoff = 1000;
  while (Date.now() < end) {
    let c: RayClient | null = null;
    let timer: ReturnType<typeof setInterval> | null = null;
    try {
      c = await RayClient.connect(URL);
      await c.loginKey(KEY);
      const p = await c.enter(PILOT);
      backoff = 1000;
      log(`Смотрю за пилотом «${p.name}»: ${where(c)}. Управляют: ${linksText(c.pilot?.state.links || [])}`);
      watch(c);
      const cc = c;
      if (EVERY > 0) timer = setInterval(() => log('Положение: ' + where(cc)), EVERY * 1000);
      const left = end - Date.now();
      await Promise.race([c.done, ...(Number.isFinite(left) ? [sleep(left)] : [])]);
      if (c.kicked) { log('Сервер отключил наблюдателя: ' + c.kicked); return 1; }
      if (c.closed) throw new RayError(Err.DISCONNECTED, 'Связь потеряна');
    } catch (e) {
      const err = e as RayError;
      if (err.code === Err.BAD_KEY || err.code === Err.NO_PILOT) { log(`Ошибка: ${err.message}`); return 1; }
      log(`Нет связи: ${err.message} — снова через ${backoff / 1000} с`);
      await sleep(backoff);
      backoff = Math.min(backoff * 2, 30_000);
    } finally {
      if (timer) clearInterval(timer);
      if (c) await c.close();
    }
  }
  log('Время наблюдения вышло');
  return 0;
}

process.exit(await main());
