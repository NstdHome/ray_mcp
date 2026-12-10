// Корабль как набор инструментов для ИИ: описания (JSON Schema) и исполнение. Ими пользуется MCP-сервер (ts/mcp/server.ts);
// у Python-агента (python/ray_mcp/tools.py) — те же имена, аргументы и ответы. Ответы — короткий текст по-русски.
import { RayClient, RayError, surface } from './client.ts';
import { Err, Nav, NAV_NAMES } from './protocol.ts';
import type { Celestial, Entity, Vec3 } from './protocol.ts';
import { distText, volText, pctText } from './format.ts';

export interface ToolDef {
  name: string;
  description: string;
  inputSchema: { type: 'object'; properties: Record<string, unknown>; required?: string[]; additionalProperties: false };
}

const obj = (properties: Record<string, unknown> = {}, required: string[] = []): ToolDef['inputSchema'] =>
  ({ type: 'object', properties, ...(required.length ? { required } : {}), additionalProperties: false });
const target = { type: 'string', description: 'id цели: из look_around или status (астероид «a12», станция «yarilo.st1», пояс «yarilo.b1»…)' };

export const TOOLS: ToolDef[] = [
  { name: 'status', description: 'Состояние пилота и корабля: где он (на станции или в космосе, что рядом), полёт и скорость, захваченные цели, модули, трюм, домашняя станция и новые сообщения игры. Начинай с него.', inputSchema: obj() },
  { name: 'look_around', description: 'Ближайшие объекты с расстояниями до поверхности: астероиды (руда и запас), корабли, станции, пояса астероидов, планеты. Их id годятся для остальных инструментов.',
    inputSchema: obj({ kind: { type: 'string', enum: ['all', 'asteroid', 'ship', 'station', 'belt', 'planet', 'star'], description: 'что показать (по умолчанию all)' },
      limit: { type: 'integer', minimum: 1, maximum: 50, description: 'сколько объектов (по умолчанию 10)' } }) },
  { name: 'undock', description: 'Отстыковаться от станции и выйти в космос.', inputSchema: obj() },
  { name: 'dock', description: 'Причалить к станции: в дальности — сразу, рядом — подлёт, далеко — варп и причаливание по прилёте (потом wait). Без station — к домашней станции.',
    inputSchema: obj({ station: { type: 'string', description: 'id станции, например yarilo.st1 (по умолчанию — домашняя)' } }) },
  { name: 'warp_to', description: 'Варп к объекту: пояс астероидов, станция, планета, далёкий астероид. Ближе 150 км варп не работает — тогда approach. Варп начинается, когда корабль разгонится и повернёт (несколько секунд); дальше — wait.',
    inputSchema: obj({ target, distance: { type: 'number', minimum: 0, maximum: 100000, description: 'выйти из варпа на столько метров раньше (по умолчанию 0)' } }, ['target']) },
  { name: 'approach', description: 'Лететь к объекту и остановиться у него (в 50 м от поверхности). Чтобы бур достал астероид, нужно быть ближе 12 км.', inputSchema: obj({ target }, ['target']) },
  { name: 'orbit', description: 'Кружить вокруг объекта на заданном расстоянии.',
    inputSchema: obj({ target, range: { type: 'number', minimum: 0, maximum: 200000, description: 'расстояние, м (по умолчанию 5000)' } }, ['target']) },
  { name: 'stop', description: 'Остановить корабль.', inputSchema: obj() },
  { name: 'lock', description: 'Захватить цель (астероид или корабль): без захвата буры не включаются. Ждёт конца захвата (около 2 с). Дальность захвата — в status.', inputSchema: obj({ target }, ['target']) },
  { name: 'activate_drills', description: 'Включить все буры по захваченному астероиду (бур достаёт на 12 км). Без target — по первой захваченной цели. Буры работают циклами и сами встают, когда трюм полон или камень кончился.',
    inputSchema: obj({ target: { type: 'string', description: 'id захваченного астероида (по умолчанию — первый захваченный)' } }) },
  { name: 'deactivate_modules', description: 'Выключить все работающие модули (бур доработает текущий цикл).', inputSchema: obj() },
  { name: 'cargo', description: 'Что в трюме, а на станции — и в ангаре: предметы, количество, объём.', inputSchema: obj() },
  { name: 'unload', description: 'Только на станции: переложить всю руду из трюма в ангар станции.', inputSchema: obj() },
  { name: 'wait', description: 'Подождать до N секунд, пока корабль летит, варпит или копает. Вернётся раньше, если трюм заполнился, корабль причалил или вышел из варпа. Отвечает сообщениями игры и кратким состоянием.',
    inputSchema: obj({ seconds: { type: 'number', minimum: 1, maximum: 120, description: 'сколько ждать, с' } }, ['seconds']) },
];

// уведомления, после которых буры стоят: модуль остановлен игрой (трюм полон, астероид выработан, цель потеряна…)
const STOPPED = new Set(['notice.module_stopped', 'notice.target_lost']);
const KIND_WORD: Record<string, string> = { asteroid: 'астероид', ship: 'корабль', station: 'станция', belt: 'пояс', planet: 'планета', star: 'звезда' };
const int = (n: number) => Math.round(n).toLocaleString('ru-RU');

/** Исполнитель инструментов над соединением с игрой: помнит, какие сообщения игры уже показаны. */
export class ShipTools {
  client: RayClient;
  seen = 0;
  constructor(client: RayClient) { this.client = client; }

  async run(name: string, args: Record<string, any> = {}): Promise<string> {
    const c = this.client;
    if (!c.pilot || !c.ship) throw new RayError(Err.NO_PILOT, 'Бот не вошёл пилотом');
    switch (name) {
      case 'status': return this.status();
      case 'look_around': return this.lookAround(args.kind, args.limit);
      case 'undock': {
        if (!c.docked) return 'Корабль уже в космосе.\n' + this.brief();
        const st = c.station!.state.name;
        await c.undock();
        await c.until(() => c.inSpace, { timeout: 15_000, what: 'выхода в космос' });
        return `Отстыковались от «${st}», корабль в космосе.\n` + this.brief();
      }
      case 'dock': {
        const id = String(args.station || c.homeStation()?.id || '');
        const st = c.celestial(id);
        if (!st || st.kind !== 'station') throw new RayError(Err.NO_TARGET, `Нет станции «${id}»: станции — в look_around kind=station`);
        if (c.docked) return `Уже на станции «${c.station!.state.name}».`;
        const d = c.distanceTo(st);
        await c.dock(id);
        const now = await c.until(() => c.docked, { timeout: 3000 }).catch(() => false);
        if (now) return `Причалили: «${st.name}».`;
        return `Курс на «${st.name}» (${distText(d)}): ${d > this.warpMin() ? 'разгон, варп и причаливание по прилёте' : 'подлёт и причаливание'}. Ждите (wait).`;
      }
      case 'warp_to': {
        const t = this.thing(args.target);
        const d = c.distanceTo(t);
        await c.warpTo(t.id, Number(args.distance) || 0);
        return `Разгон для варпа к «${t.name}» (${distText(d)}). Варп начнётся, когда корабль наберёт скорость и повернёт; дальше — wait.`;
      }
      case 'approach': {
        const t = this.thing(args.target);
        await c.approach(t.id);
        return `Летим к «${t.name}» (${t.id}), до него ${distText(c.distanceTo(t))}.`;
      }
      case 'orbit': {
        const t = this.thing(args.target), r = Number(args.range) || 5000;
        await c.orbit(t.id, r);
        return `Орбита вокруг «${t.name}» на ${distText(r)}; сейчас до него ${distText(c.distanceTo(t))}.`;
      }
      case 'stop': await c.stop(); return 'Стоп: корабль тормозит.';
      case 'lock': {
        const t = this.thing(args.target);
        await c.lock(t.id);
        const lt = c.ship.state.stats.lockTime || 2;
        const ok = await c.until(() => c.isLocked(t.id), { timeout: (lt + 5) * 1000 }).catch(() => false);
        return ok ? `Захвачено: «${t.name}» (${t.id}).` : `Захват «${t.name}» ещё идёт или сорвался — посмотрите status.`;
      }
      case 'activate_drills': return this.activateDrills(args.target);
      case 'deactivate_modules': {
        const on = c.modules.filter(m => m.state.active && !m.state.stopping);
        for (const m of on) await c.deactivate(m);
        return on.length ? `Выключаю модулей: ${on.length} (бур доработает текущий цикл).` : 'Работающих модулей нет.';
      }
      case 'cargo': return this.cargoText(true);
      case 'unload': {
        if (!c.docked || !c.cargo || !c.hangar) throw new RayError(Err.IN_SPACE, 'Выгружать можно только на станции — сначала dock');
        const ore = c.cargo.state.items.filter(it => c.type(it.type)?.cat === 'ore');
        if (!ore.length) return 'Руды в трюме нет.';
        const r = await c.moveItems(c.cargo, c.hangar, ore.map(it => it.id));
        return `В ангар «${c.station!.state.name}» переложено ${int(r.moved)} ед. руды.\n` + this.cargoText(true);
      }
      case 'wait': return this.wait(Number(args.seconds) || 10);
      default: throw new RayError(Err.NO_METHOD, 'Нет такого инструмента: ' + name);
    }
  }

  warpMin(): number {
    const r = this.client.info?.content.setting.find(s => s.id === 'rules') as { warpMin?: number } | undefined;
    return r?.warpMin || 150_000;
  }

  /** Цель по id: сущность обзора или небесное тело; нет — понятная ошибка. */
  thing(id: unknown): Entity | Celestial {
    const t = typeof id === 'string' ? this.client.thing(id) : undefined;
    if (!t) throw new RayError(Err.NO_TARGET, `Нет цели «${String(id)}» — возьмите id из look_around`);
    return t;
  }

  /** Откуда мерить: свой корабль, а на станции — сама станция. */
  origin(): { pos: Vec3; radius?: number } | undefined {
    const c = this.client;
    return c.me || (c.station ? c.celestial(c.station.state.id) : undefined);
  }

  describe(t: Entity | Celestial): string {
    const c = this.client;
    if (t.kind === 'asteroid') return `астероид «${t.name}», ${int(t.qty)} ед.`;
    if (t.kind === 'ship') return `корабль «${c.typeName(t.hull)}» пилота ${t.name}`;
    return `${KIND_WORD[t.kind] || t.kind} «${t.name}»`;
  }

  lookAround(kind = 'all', limit = 10): string {
    const c = this.client, o = this.origin();
    if (!o) return 'Корабль не в космосе и не на станции.';
    const n = Math.max(1, Math.min(50, Number(limit) || 10));
    const all: Array<Entity | Celestial> = [...[...c.view.values()].filter(e => !e.far), ...c.celestials];
    const meId = c.me?.id, here = c.station?.state.id;
    const list = all
      .filter(t => t.id !== meId && t.id !== here && (kind === 'all' || !kind || t.kind === kind))
      .map(t => ({ t, d: surface(o, t) }))
      .sort((a, b) => a.d - b.d)
      .slice(0, n);
    const head = c.docked ? `На станции «${c.station!.state.name}»; расстояния — от неё.` : `Вокруг корабля (ближайшие ${list.length}):`;
    if (!list.length) return head + '\nНичего не видно' + (kind && kind !== 'all' ? ` (${KIND_WORD[kind] || kind})` : '') + '.';
    return head + '\n' + list.map(({ t, d }) => `${t.id} · ${this.describe(t)} · ${distText(d)}`).join('\n');
  }

  async activateDrills(id?: string): Promise<string> {
    const c = this.client;
    const drills = c.drills();
    if (!drills.length) throw new RayError(Err.NO_ITEM, 'На корабле нет буров');
    const tid = id || c.lockedTargets().find(x => c.view.get(x)?.kind === 'asteroid');
    if (!tid) throw new RayError(Err.NOT_LOCKED, 'Нет захваченного астероида: сначала lock');
    const t = this.thing(tid);
    const errors: string[] = [];
    let asked = 0;
    for (const m of drills) {
      if (m.state.active && !m.state.stopping && m.state.target === tid) continue;
      try { await c.activate(m, tid); asked++; } catch (e) { errors.push((e as Error).message); }
    }
    const on = () => c.drills().filter(m => m.state.active && !m.state.stopping && m.state.target === tid).length;
    if (asked) await c.until(() => on() >= drills.length - errors.length, { timeout: 3000 }).catch(() => 0);
    const range = Math.min(...drills.map(m => c.type(m.state.type)?.range || 0));
    return `Буры работают: ${on()} из ${drills.length} по «${t.name}» (${tid}), до него ${distText(c.distanceTo(t))}, дальность бура ${distText(range)}.`
      + (errors.length ? '\nНе включились: ' + [...new Set(errors)].join('; ') : '');
  }

  cargoText(withHangar: boolean): string {
    const c = this.client, cargo = c.cargo;
    const items = (inv: typeof cargo) => (inv?.state.items || [])
      .map(it => `${c.typeName(it.type)} × ${int(it.qty)} (${volText((c.type(it.type)?.volume || 0) * it.qty)})`).join(', ') || 'пусто';
    const cap = cargo?.state.capacity || 0;
    let s = `Трюм: ${volText(c.volumeOf(cargo))} из ${volText(cap)} (${pctText(c.cargoFill())}): ${items(cargo)}`;
    if (withHangar && c.hangar) s += `\nАнгар «${c.station!.state.name}»: ${items(c.hangar)}`;
    return s;
  }

  newNotices(): string[] {
    const c = this.client, out = c.notices.filter(n => n.seq > this.seen).slice(-8).map(n => n.text);
    this.seen = c.noticeSeq;
    return out;
  }

  /** Где корабль, одной строкой. */
  where(): string {
    const c = this.client;
    if (c.docked) return `на станции «${c.station!.state.name}» (${c.station!.state.id})`;
    const me = c.me;
    if (!me) return 'в космосе (корабль ещё не в обзоре)';
    if (me.nav?.mode === Nav.WARP) { const t = me.nav.target ? c.thing(me.nav.target) : undefined; return 'в варпе' + (t ? ` → «${t.name}»` : ''); }
    const near = c.celestials.filter(x => x.kind !== 'star').map(x => ({ x, d: surface(me, x) })).sort((a, b) => a.d - b.d)[0];
    const rocks = c.asteroids().length;
    return 'в космосе' + (near ? `, ближе всего «${near.x.name}» (${near.x.id}) — ${distText(near.d)}` : '') + `; астероидов в обзоре: ${rocks}`;
  }

  brief(): string {
    const c = this.client, me = c.me;
    const parts = ['Где: ' + this.where()];
    if (me && me.nav?.mode !== Nav.WARP) {
      const v = Math.hypot(...me.vel);
      const t = me.nav?.target ? ` → ${me.nav.target}` : '';
      parts.push(`Полёт: ${NAV_NAMES[me.nav?.mode ?? 0]}${t}, ${int(v)} из ${int(me.vmax)} м/с`);
    }
    parts.push(`Трюм: ${pctText(c.cargoFill())}`);
    return parts.join('\n');
  }

  status(): string {
    const c = this.client, p = c.pilot!.state, ship = c.ship!.state;
    const race = p.race ? c.info?.content.race.find(r => r.id === p.race)?.name || p.race : 'не выбрана';
    const home = c.homeStation();
    const lines = [`Пилот: ${p.name}, раса: ${race}; дом — ${home ? `«${home.name}» (${home.id})` : 'неизвестен'}`];
    lines.push(...this.brief().split('\n').filter(l => !l.startsWith('Трюм')));
    lines.push(`Корабль: «${ship.name}» (${ship.hull}); захват до ${distText(ship.stats.lockRange)}, целей до ${ship.stats.maxTargets}`);
    const targets = ship.targets.map(t => `${t.id} — ${t.locked ? 'захвачена' : 'захватывается'}` + (c.view.has(t.id) ? `, ${distText(c.distanceTo(t.id))}` : ''));
    lines.push('Цели: ' + (targets.join('; ') || 'нет'));
    const mods = c.modules.map((m, i) => {
      const s = m.state, name = c.typeName(s.type);
      const what = s.active ? (s.stopping ? 'выключается' : 'работает' + (s.target ? ' по ' + s.target : '')) : 'выключен';
      return `#${i} ${name} — ${what}`;
    });
    lines.push('Модули: ' + (mods.join('; ') || 'нет'));
    lines.push(this.cargoText(false));
    const news = this.newNotices();
    if (news.length) lines.push('Сообщения игры: ' + news.join(' | '));
    return lines.join('\n');
  }

  async wait(seconds: number): Promise<string> {
    const c = this.client, s = Math.max(1, Math.min(120, seconds));
    const t0 = Date.now(), docked0 = c.docked, seq0 = c.noticeSeq, full0 = c.cargoFill() >= 0.999;
    let warped = c.warping;   // варп, начатый и до, и во время ожидания: вернуться, когда он кончится
    const why = () => {
      if (c.docked !== docked0) return c.docked ? 'корабль причалил' : 'корабль в космосе';
      if (c.warping) warped = true;
      else if (warped && c.me) return 'варп окончен';
      if (c.notices.some(n => n.seq > seq0 && STOPPED.has(n.key))) return 'буры остановились';
      if (!full0 && c.cargoFill() >= 0.999) return 'трюм полон';
      return '';
    };
    const reason = await c.until(why, { timeout: s * 1000 }).catch(e => { if ((e as RayError).code === Err.TIMEOUT) return ''; throw e; });
    const took = Math.round((Date.now() - t0) / 1000);
    return `Прошло ${took} с${reason ? ' — ' + reason : ''}.\n` + this.status();
  }
}
