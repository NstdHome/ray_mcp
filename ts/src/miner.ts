// Шахтёр: отстыковаться, варп к поясу, подлететь к ближайшему астероиду, захватить, включить все буры; трюм почти
// полон — домой, на станцию, руду в ангар; и снова. Каждый шаг пишет в лог по-русски.
//
//   const m = new Miner({ key: process.env.RAY_KEY, pilot: 'Стриж-137', log: makeLog('[Стриж] ') });
//   const { code, summary } = await m.run();          // m.stop() — остановить
//
// Своё соединение у каждого шахтёра: один ключ API может вести сколько угодно пилотов, каждого — своим соединением.
// Связь пропала — переподключается с нарастающей паузой (1 → 30 с); пилот ждёт его в игре 2 минуты.
import { RayClient, RayError, sleep, env, DEFAULT_URL } from './client.ts';
import { Err } from './protocol.ts';
import type { AsteroidEntity, Celestial } from './protocol.ts';
import { makeLog, distText, volText, pctText } from './format.ts';

export interface MinerOptions {
  /** адрес игры (по умолчанию RAY_URL, иначе ws://localhost:8773/ws) */
  url?: string;
  /** ключ API (по умолчанию RAY_KEY) */
  key?: string;
  /** пилот: имя или id (по умолчанию RAY_PILOT, иначе первый незаблокированный) */
  pilot?: string;
  /** пояс: id или имя (без него — ближайший, где есть камни) */
  belt?: string;
  /** с какой заполненности трюма лететь домой, 0.05…1 */
  full?: number;
  /** один рейс и выход */
  once?: boolean;
  /** выйти через столько секунд (0 — без предела) */
  maxSeconds?: number;
  /** язык сообщений сервера: 'ru' | 'en' */
  lang?: string;
  log?: (msg: string) => void;
}

/** Что сделал шахтёр — печатается строкой «СВОДКА {…}», её читают тесты. */
export interface MinerSummary {
  pilot: string;
  undocked: number; warps: number; locked: number; mined: number; docked: number; unloaded: number; trips: number;
  reconnects: number;
  /** контрольных сумм полёта, что сошлись с сервером, и сколько раз полёт разошёлся (должно быть 0) */
  sums: number; lost: number;
  reason: string;
}

class Stop extends Error {}

/** Ошибки, после которых пробовать снова нет смысла. */
export const FATAL = new Set<string>([Err.BAD_KEY, Err.KEY_DENIED, Err.NO_PILOT, Err.PILOT_LOCKED, Err.BAD_REQUEST]);

export class Miner {
  url: string; key?: string; pilot?: string; belt?: string; full: number; once: boolean; lang?: string;
  log: (msg: string) => void;
  summary: MinerSummary = { pilot: '', undocked: 0, warps: 0, locked: 0, mined: 0, docked: 0, unloaded: 0, trips: 0, reconnects: 0, sums: 0, lost: 0, reason: '' };
  deadline: number;
  stopping = false;
  current: RayClient | null = null;
  emptyBelts = new Set<string>();
  homeId: string | null = null;

  constructor(o: MinerOptions = {}) {
    this.url = o.url || env('RAY_URL') || DEFAULT_URL;
    this.key = o.key ?? env('RAY_KEY');
    this.pilot = o.pilot ?? env('RAY_PILOT');
    this.belt = o.belt ?? env('RAY_BELT');
    this.full = Math.min(1, Math.max(0.05, o.full || 0.95));
    this.once = Boolean(o.once);
    this.lang = o.lang;
    this.log = o.log || makeLog();
    this.deadline = o.maxSeconds && o.maxSeconds > 0 ? Date.now() + o.maxSeconds * 1000 : Infinity;
  }

  /** Остановить: текущий шаг прерывается, соединение закрывается, run() возвращает сводку. */
  stop(): void {
    if (this.stopping) return;
    this.stopping = true;
    this.log('Останавливаюсь…');
    void this.current?.close();
  }

  left(): number { return this.deadline - Date.now(); }
  check(): void { if (this.stopping || this.left() <= 0) throw new Stop('стоп'); }

  /** Ждать условия, но не дольше, чем осталось времени у шахтёра. */
  async wait<T>(c: RayClient, pred: () => T, timeout: number, what: string): Promise<NonNullable<T>> {
    this.check();
    try {
      return await c.until(pred, { timeout: Math.min(timeout, this.left()), what });
    } catch (e) {
      if (e instanceof RayError && e.code === Err.TIMEOUT && this.left() <= 0) throw new Stop('время вышло');
      if (e instanceof RayError && e.code === Err.DISCONNECTED && this.stopping) throw new Stop('стоп');
      throw e;
    }
  }

  oreUnits(c: RayClient): number {
    return (c.cargo?.state.items || []).filter(it => c.type(it.type)?.cat === 'ore').reduce((n, it) => n + it.qty, 0);
  }

  /** Правила полёта из данных игры (setting 'rules'): warpMin — ближе этого варп не прыгает. */
  warpMin(c: RayClient): number {
    const r = c.info?.content.setting.find(s => s.id === 'rules') as { warpMin?: number } | undefined;
    return r?.warpMin || 150_000;
  }

  chooseBelt(c: RayClient): Celestial {
    const belts = c.celestials.filter(x => x.kind === 'belt');
    if (!belts.length) throw new RayError(Err.NO_TARGET, 'В системе нет поясов астероидов');
    if (this.belt) {
      const q = this.belt.toLowerCase(), b = belts.find(x => x.id === this.belt || x.name.toLowerCase() === q);
      if (!b) throw new RayError(Err.NO_TARGET, 'Нет пояса «' + this.belt + '»; есть: ' + belts.map(x => x.id + ' (' + x.name + ')').join(', '));
      return b;
    }
    const fresh = belts.filter(b => !this.emptyBelts.has(b.id));
    if (!fresh.length) this.emptyBelts.clear();
    return (fresh.length ? fresh : belts).sort((a, b) => c.distanceTo(a) - c.distanceTo(b))[0];
  }

  async warpToBelt(c: RayClient): Promise<void> {
    const belt = this.chooseBelt(c);
    this.log(`Варп к поясу «${belt.name}» (${belt.id}), до него ${distText(c.distanceTo(belt))}`);
    try {
      await c.warpTo(belt.id);
    } catch (e) {
      if (e instanceof RayError && e.code === Err.TOO_CLOSE) {
        this.log('Пояс рядом, но камней в обзоре нет — беру другой пояс');
        this.emptyBelts.add(belt.id);
        return;
      }
      throw e;
    }
    await this.wait(c, () => c.warping, 60_000, 'начала варпа');
    this.summary.warps++;
    this.log('Варп начался');
    await this.wait(c, () => c.me && !c.warping, 300_000, 'конца варпа');
    this.log(`Вышел из варпа у «${belt.name}»; астероидов в обзоре: ${c.asteroids().length}`);
    if (!c.asteroids().length) this.emptyBelts.add(belt.id);
  }

  async mineRock(c: RayClient, rock: AsteroidEntity): Promise<void> {
    const drills = c.drills();
    if (!drills.length) throw new RayError(Err.NO_ITEM, 'На корабле нет буров — поставьте бур на станции');
    const range = Math.min(...drills.map(m => c.type(m.state.type)?.range || 10_000));
    const want = range * 0.8;
    let d = c.distanceTo(rock);
    this.log(`Цель: астероид «${rock.name}» ${rock.id} — ${rock.qty.toLocaleString('ru-RU')} ед. руды, ${distText(d)}`);

    if (d > this.warpMin(c)) {
      this.log('Далеко — варп к астероиду');
      await c.warpTo(rock.id, Math.min(want, 5000));
      await this.wait(c, () => c.warping, 60_000, 'начала варпа');
      await this.wait(c, () => c.me && !c.warping, 300_000, 'конца варпа');
      d = c.distanceTo(rock.id);
    }
    if (d > want) {
      this.log(`Сближаюсь: буру нужно ${distText(range)}, до камня ${distText(d)}`);
      await c.approach(rock.id);
      const speed = c.ship?.state.stats.maxSpeed || 200;
      await this.wait(c, () => !c.view.has(rock.id) || c.distanceTo(rock.id) <= want, Math.max(60_000, (d / speed) * 3000), 'подлёта к астероиду');
      if (!c.view.has(rock.id)) { this.log('Астероид пропал из обзора'); return; }
      this.log(`Подлетел: до камня ${distText(c.distanceTo(rock.id))}`);
    }

    if (!c.isLocked(rock.id)) {
      this.log('Захватываю цель');
      try {
        await c.lock(rock.id);
      } catch (e) {
        if (!(e instanceof RayError && e.code === Err.TOO_MANY_TARGETS)) throw e;
        for (const t of c.ship?.state.targets || []) if (t.id !== rock.id) await c.unlock(t.id);
        await this.wait(c, () => (c.ship?.state.targets || []).length === 0, 10_000, 'снятия захватов');
        await c.lock(rock.id);
      }
      const lockTime = c.ship?.state.stats.lockTime || 2;
      await this.wait(c, () => c.isLocked(rock.id) || !c.view.has(rock.id), (lockTime + 10) * 1000, 'захвата цели');
      if (!c.isLocked(rock.id)) { this.log('Захват сорвался — астероид пропал'); return; }
      this.summary.locked++;
      this.log('Цель захвачена');
    }

    const toStart = c.drills().filter(m => !m.state.active || m.state.stopping);
    for (const m of toStart) await c.activate(m, rock.id);
    // буры включаются на следующем тике; какой-то может и не включиться (сервер скажет почему — в сообщении игры)
    const on = () => c.drills().filter(m => m.state.active && !m.state.stopping && m.state.target === rock.id);
    await this.wait(c, () => on().length >= toStart.length, 5_000, 'включения буров').catch(e => { if (e instanceof Stop || !on().length) throw e; });
    this.log(`Буры работают: ${c.drills().filter(m => m.state.active).length} шт. по «${rock.name}»`);

    // копаем, пока трюм не наберётся, камень не кончится или буры не встанут сами
    await this.wait(c, () => c.cargoFill() >= this.full || !c.view.has(rock.id) || c.drills().every(m => !m.state.active), 15 * 60_000, 'заполнения трюма');
    const cap = c.cargo?.state.capacity || 0;
    this.log(`Трюм: ${volText(c.volumeOf(c.cargo))} из ${volText(cap)} (${pctText(c.cargoFill())})`);
  }

  async goHome(c: RayClient, home: Celestial): Promise<void> {
    this.log(`Трюм заполнен на ${pctText(c.cargoFill())} — лечу домой, на «${home.name}»`);
    for (const m of c.modules) if (m.state.active && !m.state.stopping) await c.deactivate(m);
    await c.dock(home.id);
    await this.wait(c, () => c.docked, 10 * 60_000, 'причаливания');
    this.summary.docked++;
    this.summary.trips++;
    this.log(`Причалил: «${c.station?.state.name}»`);
  }

  async unload(c: RayClient): Promise<void> {
    const cargo = c.cargo, hangar = c.hangar;
    if (!cargo || !hangar) return;
    const ore = cargo.state.items.filter(it => c.type(it.type)?.cat === 'ore');
    if (!ore.length) return;
    const what = ore.map(it => c.typeName(it.type) + ' × ' + it.qty.toLocaleString('ru-RU')).join(', ');
    const r = await c.moveItems(cargo, hangar, ore.map(it => it.id));
    this.summary.unloaded += r.moved;
    this.log(`Выгрузил руду в ангар: ${r.moved.toLocaleString('ru-RU')} ед. (${what})`);
  }

  async mineLoop(c: RayClient, home: Celestial): Promise<void> {
    for (;;) {
      this.check();
      if (c.docked) {
        await this.unload(c);
        if (this.once && this.summary.trips > 0) { this.summary.reason = 'рейс сделан'; return; }
        this.log(`Отстыковываюсь от «${c.station?.state.name}»`);
        await c.undock();
        await this.wait(c, () => c.inSpace, 30_000, 'выхода в космос');
        this.summary.undocked++;
        this.log('В космосе');
        continue;
      }
      await this.wait(c, () => c.me, 15_000, 'своего корабля в обзоре');
      if (c.warping) {
        this.log('Корабль в варпе — жду выхода');
        await this.wait(c, () => c.me && !c.warping, 300_000, 'конца варпа');
        continue;
      }
      if (c.cargoFill() >= this.full) { await this.goHome(c, home); continue; }
      const rocks = c.asteroids().filter(a => a.qty > 0).sort((a, b) => c.distanceTo(a) - c.distanceTo(b));
      if (!rocks.length) { await this.warpToBelt(c); continue; }
      await this.mineRock(c, rocks[0]);
    }
  }

  async session(c: RayClient): Promise<void> {
    const r = await c.loginKey(this.key);
    this.log(`Вошёл по ключу «${r.account.bot}»; пилоты аккаунта: ${c.pilots.map(p => p.name).join(', ')}`);
    const p = await c.enter(this.pilot);
    this.summary.pilot = p.name;
    this.homeId ||= c.station?.state.id || c.homeStation()?.id || null;
    const home = this.homeId ? c.celestial(this.homeId) : undefined;
    if (!home) throw new RayError(Err.NO_TARGET, 'Не нашёл домашнюю станцию');
    this.log(`Пилот «${p.name}», ${c.docked ? 'на станции «' + c.station?.state.name + '»' : 'в космосе'}; дом — «${home.name}»`);

    let ore = this.oreUnits(c);
    c.on('event', (obj, name) => {
      if (name !== 'changed' || obj !== c.cargo) return;
      const n = this.oreUnits(c);
      if (n > ore) this.summary.mined += n - ore;
      ore = n;
    });
    c.on('notice', (text: string) => this.log('Игра: ' + text));

    let errors = 0;
    for (;;) {
      try {
        await this.mineLoop(c, home);
        return;
      } catch (e) {
        if (!(e instanceof RayError) || e.code === Err.DISCONNECTED || FATAL.has(e.code)) throw e;
        if (++errors > 20) throw e;
        this.log(`Помеха: ${e.message} (${e.code}) — начинаю шаг заново`);
        await sleep(2000);
      }
    }
  }

  /** Работать до конца: один рейс (once), предел времени, stop() или ошибка, после которой пробовать нет смысла. */
  async run(): Promise<{ code: number; summary: MinerSummary }> {
    const s = this.summary;
    if (!this.key) { this.log('Нет ключа API: задайте RAY_KEY (в игре: Профиль → Ключи API)'); s.reason = 'нет ключа'; return { code: 2, summary: s }; }
    this.log(`Шахтёр запущен: ${this.url}${this.once ? ', один рейс' : ''}${Number.isFinite(this.deadline) ? ', не дольше ' + Math.round(this.left() / 1000) + ' с' : ''}; домой при трюме ${pctText(this.full)}`);
    let backoff = 1000, code = 0;
    for (;;) {
      let c: RayClient | null = null;
      try {
        c = this.current = await RayClient.connect(this.url, { log: m => this.log('[связь] ' + m), lang: this.lang });
        backoff = 1000;
        await this.session(c);
        break;
      } catch (e) {
        const err = e as RayError;
        if (e instanceof Stop || this.stopping || this.left() <= 0) { s.reason ||= this.stopping ? 'остановлен' : 'время вышло'; break; }
        if (c?.kicked) { this.log('Сервер отключил бота: ' + c.kicked); s.reason = 'отключён сервером'; code = 1; break; }
        if (e instanceof RayError && FATAL.has(err.code)) { this.log(`Ошибка: ${err.message} (${err.code})`); s.reason = err.code; code = 1; break; }
        s.reconnects++;
        this.log(`Нет связи или сбой: ${err.message}${err.code ? ' (' + err.code + ')' : ''} — переподключаюсь через ${backoff / 1000} с`);
        await sleep(Math.min(backoff, Math.max(0, this.left())));
        backoff = Math.min(backoff * 2, 30_000);
      } finally {
        if (c) { s.sums += c.sums; s.lost += c.lost; await c.close(); }
        this.current = null;
      }
    }
    this.log(`Итог: вылетов ${s.undocked}, варпов ${s.warps}, захватов ${s.locked}, добыто ${s.mined} ед. руды, `
      + `причаливаний ${s.docked}, выгружено ${s.unloaded} ед.; полёт сверен с сервером ${s.sums} раз, расхождений ${s.lost}`
      + (s.reason ? ' — ' + s.reason : ''));
    return { code, summary: s };
  }
}
