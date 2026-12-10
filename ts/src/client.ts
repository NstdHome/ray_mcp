// RayClient — клиент протокола игры «Луч» для ботов на TypeScript (Node 22: глобальный WebSocket, без зависимостей).
//
//   const c = await RayClient.connect();            // адрес — из RAY_URL, иначе ws://localhost:8773/ws
//   await c.loginKey();                             // ключ — из RAY_KEY (делается в игре: Профиль → Ключи API)
//   await c.enter('Стриж-137');                     // пилот по имени или id; без аргумента — первый
//   await c.undock();
//   await c.until(() => c.me);                      // свой корабль появился в обзоре
//
// Что внутри: схема из HELLO, объекты сервера (Account, Pilot, Ship, Module, Inventory, Station) по id, живой обзор
// `view` (что видит корабль), пинг раз в 10 с, ограничение вызовов (не больше 25 в секунду), ошибки — RayError {code, message}.
//
// Полёт клиент считает сам, как браузер игрока: сервер присылает корабль один раз, дальше — только повороты его курса
// (приказ, начало варпа, новая скорость), а места и скорости между ними клиент получает теми же подшагами, что сервер,
// до бита (ts/flight — копии файлов игры). Время от времени сервер присылает контрольную сумму; не сошлась — клиент
// сам просит обзор заново (Ship.resync). sums и lost — сколько сумм сошлось и сколько раз полёт пришлось брать заново.
import { Pkt, Err, Nav, PING_MS, DEAD_MS } from './protocol.ts';
import { Mirror } from '../flight/mirror.js';
import { setRules } from '../flight/motion.js';
import type {
  ClassSchema, HelloInfo, Entity, ShipEntity, AsteroidEntity, TickView, Celestial, TypeInfo, PilotCard, AccountState,
  PilotState, ShipState, ModuleState, InventoryState, StationState, ActedEvent, Vec3,
} from './protocol.ts';

export const DEFAULT_URL = 'ws://localhost:8773/ws';

/** Адрес с языком сообщений: ?lang=ru|en (язык, уже заданный в адресе, остаётся). */
export function withLang(url: string, lang?: string): string {
  if (!lang || /[?&]lang=/.test(url)) return url;
  return url + (url.includes('?') ? '&' : '?') + 'lang=' + encodeURIComponent(lang);
}

/** Переменная окружения (в Node), иначе undefined. */
export function env(name: string): string | undefined {
  const p = (globalThis as { process?: { env?: Record<string, string | undefined> } }).process;
  const v = p?.env?.[name];
  return v === undefined || v === '' ? undefined : v;
}

/**
 * Ошибка вызова: code — вид (см. Err), key и args — точная причина (ключ словаря lang/*.json и параметры),
 * message — для человека, на языке соединения.
 */
export class RayError extends Error {
  code: string;
  key?: string;
  args?: Record<string, unknown>;
  data: unknown;
  constructor(code: string, message?: string, data?: unknown, key?: string, args?: Record<string, unknown>) {
    super(message || code);
    this.name = 'RayError';
    this.code = code;
    this.data = data;
    this.key = key;
    this.args = args;
  }
}

export type Handler = (data: any, obj: RemoteObject) => void;

/** Объект сервера, как его видит клиент: id, имя класса, состояние (state) и события. */
export class RemoteObject<S = any> {
  client: RayClient;
  id: number;
  classId: number;
  cls: string;
  state: S;
  removed = false;
  handlers = new Map<string, Set<Handler>>();

  constructor(client: RayClient, id: number, classId: number, cls: string, state: S) {
    this.client = client;
    this.id = id;
    this.classId = classId;
    this.cls = cls;
    this.state = state;
  }

  /** Вызвать метод объекта на сервере. */
  call<T = any>(method: string, args: Record<string, unknown> = {}): Promise<T> {
    return this.client.call<T>(this, method, args);
  }

  /** Подписаться на событие объекта ('changed', 'notice', 'acted', 'kicked'…). Возвращает функцию отписки. */
  on(event: string, fn: Handler): () => void {
    let set = this.handlers.get(event);
    if (!set) this.handlers.set(event, (set = new Set()));
    set.add(fn);
    return () => set.delete(fn);
  }

  fire(event: string, data: unknown): void {
    for (const fn of this.handlers.get(event) || []) {
      try { fn(data, this); } catch (e) { this.client.log('ошибка в обработчике ' + this.cls + '.' + event + ': ' + String(e)); }
    }
  }
}

export interface ConnectOptions {
  /** Куда писать служебные сообщения клиента (по умолчанию — никуда). */
  log?: (msg: string) => void;
  /** Сколько вызовов в секунду клиент себе позволяет (сервер режет всё сверх 30). */
  callsPerSecond?: number;
  /** Сколько ждать ответа на вызов, мс. */
  callTimeoutMs?: number;
  /** Сколько ждать соединения и HELLO, мс. */
  connectTimeoutMs?: number;
  /** Язык сообщений сервера: 'ru' или 'en' (по умолчанию — RAY_LANG, иначе русский). */
  lang?: string;
}

/** Сообщение игры пилоту: key и args — для кода, text — для человека (на языке соединения). */
export interface Notice { at: number; seq: number; key: string; args: Record<string, unknown>; text: string }

type Waiter = { check: () => boolean; reject: (e: Error) => void };
type Pending = { resolve: (v: any) => void; reject: (e: Error) => void; timer: ReturnType<typeof setTimeout> };

export const sleep = (ms: number) => new Promise<void>(r => setTimeout(r, ms));

// ---- геометрия: позиции — [x, y, z] в метрах ----
export const dist = (a: Vec3, b: Vec3) => Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]);
/** Расстояние между поверхностями — то, что показывает обзор и по чему считаются дальности. */
export const surface = (a: { pos: Vec3; radius?: number }, b: { pos: Vec3; radius?: number }) =>
  Math.max(0, dist(a.pos, b.pos) - (a.radius || 0) - (b.radius || 0));

export class RayClient {
  url: string;
  ws: WebSocket | null = null;
  schema: ClassSchema[] = [];
  info: HelloInfo | null = null;
  /** Все объекты сервера на этом соединении: id → объект. */
  objects = new Map<number, RemoteObject>();
  /** Что знает пилот о космосе вокруг, и его полёт — как у сервера (ts/flight/mirror.js). */
  mirror = new Mirror();
  /**
   * Что знает корабль в космосе: id сущности → сущность (корабли и астероиды). На станции пусто. Корабли с far — дальше
   * сетки от своего (вокруг них летают видимые): их места клиент считает, но в ships(), asteroids() и nearest() их нет.
   */
  view: Map<string, Entity> = this.mirror.entities;
  /** Контрольных сумм сервера, что сошлись с полётом клиента. */
  sums = 0;
  /** Сколько раз полёт клиента разошёлся с сервером и обзор брался заново (Ship.resync). Должно быть 0. */
  lost = 0;
  resyncAt = 0;
  tick = 0;
  /** Время мира, с. */
  time = 0;
  /** Последние сообщения игры пилоту (событие Pilot 'notice'). */
  notices: Notice[] = [];
  noticeSeq = 0;
  closed = false;
  closeCode = 0;
  closeReason = '';
  /** Причина, по которой сервер отключил бота (ключ удалён, слишком много соединений на пилота). */
  kicked: string | null = null;
  /** Промис закрытия соединения: { code, reason }. */
  done: Promise<{ code: number; reason: string }>;

  log: (msg: string) => void;
  callsPerSecond: number;
  callTimeoutMs: number;
  connectTimeoutMs: number;

  nextCall = 1;
  pending = new Map<number, Pending>();
  waiters = new Set<Waiter>();
  listeners = new Map<string, Set<(...a: any[]) => void>>();
  sent: number[] = [];
  pingAt = 0;
  pongAt = 0;
  pinger: ReturnType<typeof setInterval> | null = null;
  types: Map<string, TypeInfo> | null = null;
  resolveDone: (v: { code: number; reason: string }) => void = () => {};

  constructor(url: string = env('RAY_URL') || DEFAULT_URL, opts: ConnectOptions = {}) {
    this.url = withLang(url, opts.lang || env('RAY_LANG'));
    this.log = opts.log || (() => {});
    this.callsPerSecond = opts.callsPerSecond ?? 25;
    this.callTimeoutMs = opts.callTimeoutMs ?? 20_000;
    this.connectTimeoutMs = opts.connectTimeoutMs ?? 10_000;
    this.done = new Promise(r => { this.resolveDone = r; });
  }

  /** Соединиться и дождаться HELLO и лобби. */
  static async connect(url?: string, opts: ConnectOptions = {}): Promise<RayClient> {
    const c = new RayClient(url || env('RAY_URL') || DEFAULT_URL, opts);
    await c.open();
    return c;
  }

  open(): Promise<this> {
    return new Promise((resolve, reject) => {
      let hello = false;
      const fail = (msg: string) => { if (!hello) { hello = true; reject(new RayError(Err.DISCONNECTED, msg)); } };
      const timer = setTimeout(() => { fail('Сервер не ответил за ' + this.connectTimeoutMs / 1000 + ' с: ' + this.url); this.ws?.close(); }, this.connectTimeoutMs);
      let ws: WebSocket;
      try { ws = this.ws = new WebSocket(this.url); } catch (e) { clearTimeout(timer); reject(new RayError(Err.DISCONNECTED, 'Плохой адрес сервера: ' + this.url)); return; }
      ws.onmessage = (e: MessageEvent) => {
        let p: any;
        try { p = JSON.parse(String(e.data)); } catch { return; }
        if (!Array.isArray(p)) return;
        this.receive(p);
        // лобби приходит сразу за HELLO отдельным пакетом: вход готов, когда есть и то и другое
        if (!hello && this.info && this.find('Lobby')) { hello = true; clearTimeout(timer); this.startPing(); resolve(this); }
      };
      ws.onerror = () => {};
      ws.onclose = (e: CloseEvent) => {
        clearTimeout(timer);
        fail('Нет связи с сервером: ' + this.url);
        this.onClosed(e.code, e.reason);
      };
    });
  }

  // ---------------- входящие пакеты ----------------
  receive(p: any[]): void {
    switch (p[0]) {
      case Pkt.HELLO: {
        this.schema = p[1];
        this.info = p[2];
        this.time = this.info?.time ?? 0;
        this.types = null;
        // правила полёта (сетка, дальность сближения…) — из данных игры, как у сервера
        const rules = this.info?.content?.setting?.find(s => s.id === 'rules');
        if (rules) setRules(rules);
        break;
      }
      case Pkt.ADD: {
        const cls = this.schema[p[2]]?.name || 'Class' + p[2];
        let obj = this.objects.get(p[1]);
        if (obj) { obj.state = p[3]; obj.removed = false; } else {
          obj = new RemoteObject(this, p[1], p[2], cls, p[3]);
          this.objects.set(obj.id, obj);
        }
        if (cls === 'Pilot') this.watchPilot(obj);
        if (cls === 'Lobby') obj.on('kicked', d => { this.kicked = d?.text || d?.key || 'kicked'; this.emit('kicked', this.kicked, d); });
        this.emit('add', obj);
        break;
      }
      case Pkt.REMOVE: {
        const obj = this.objects.get(p[1]);
        if (!obj) break;
        obj.removed = true;
        this.objects.delete(obj.id);
        this.emit('remove', obj);
        break;
      }
      case Pkt.EVENT: {
        const obj = this.objects.get(p[1]);
        if (!obj) break;
        const name = this.schema[obj.classId]?.events[p[2]] || 'event' + p[2];
        const data = p[3];
        if (name === 'changed' && data && typeof data === 'object') {
          Object.assign(obj.state as object, data);
          // корабль на станции: обзора больше нет (следующий начнётся с reset)
          if (obj.cls === 'Ship' && 'entity' in data && data.entity == null) this.mirror.clear();
        }
        obj.fire(name, data);
        this.emit('event', obj, name, data);
        break;
      }
      case Pkt.RESULT: {
        const r = this.pending.get(p[1]);
        if (!r) break;
        this.pending.delete(p[1]);
        clearTimeout(r.timer);
        if (p[2]) r.resolve(p[3]);
        else r.reject(new RayError(p[3]?.code || Err.INTERNAL, p[3]?.message, p[3]?.data, p[3]?.key, p[3]?.args));
        break;
      }
      case Pkt.TICK: {
        this.tick = p[1];
        this.time = p[2];
        const v: TickView = p[3] || {};
        const m = this.mirror, sys = this.pilot?.state.system;
        if (sys && m.system !== sys) m.setSystem(sys);
        m.self = this.ship?.state.entity ?? null;
        const was = m.lost;
        m.apply(p[1], p[2], v);
        if (v.sum != null && !m.lost) this.sums++;
        if (m.lost) {
          if (!was) this.lost++;
          this.resync();
        }
        this.emit('tick', v);
        break;
      }
      case Pkt.PING:
        this.send([Pkt.PONG, p[1]]);
        break;
      case Pkt.PONG:
        this.pongAt = Date.now();
        break;
    }
    this.checkWaiters();
  }

  watchPilot(p: RemoteObject): void {
    p.on('notice', d => {
      const n: Notice = { at: Date.now(), seq: ++this.noticeSeq, key: String(d?.key ?? ''), args: d?.args || {}, text: String(d?.text ?? '') };
      this.notices.push(n);
      if (this.notices.length > 50) this.notices.shift();
      this.emit('notice', n.text, n);
    });
    p.on('acted', d => this.emit('acted', d as ActedEvent));
  }

  // ---------------- события самого клиента ----------------
  /**
   * Подписка на события клиента: 'add' (obj), 'remove' (obj), 'event' (obj, name, data), 'tick' (view),
   * 'notice' (text, notice), 'acted' ({by, cls, method, args}), 'kicked' (text, {key, args, text}), 'close' (code, reason).
   * Возвращает функцию отписки.
   */
  on(event: string, fn: (...a: any[]) => void): () => void {
    let set = this.listeners.get(event);
    if (!set) this.listeners.set(event, (set = new Set()));
    set.add(fn);
    return () => set.delete(fn);
  }

  emit(event: string, ...a: unknown[]): void {
    for (const fn of this.listeners.get(event) || []) {
      try { fn(...a); } catch (e) { this.log('ошибка в обработчике ' + event + ': ' + String(e)); }
    }
  }

  // ---------------- вызовы ----------------
  send(p: unknown[]): void { if (this.ws?.readyState === 1) this.ws.send(JSON.stringify(p)); }

  /** Объект по ссылке: сам объект, его id или имя класса (первый объект этого класса). */
  resolve(target: RemoteObject | number | string): RemoteObject | null {
    if (target instanceof RemoteObject) return target;
    if (typeof target === 'number') return this.objects.get(target) || null;
    return this.find(target);
  }

  /** Вызвать метод объекта: call(ship, 'approach', { target: 'a12' }) или call('Ship', 'stop'). */
  async call<T = any>(target: RemoteObject | number | string, method: string, args: Record<string, unknown> = {}): Promise<T> {
    const obj = this.resolve(target);
    if (!obj || obj.removed) throw new RayError(Err.NO_OBJECT, 'Нет такого объекта: ' + String(target instanceof RemoteObject ? target.cls + '#' + target.id : target));
    const idx = this.schema[obj.classId]?.rpc.indexOf(method) ?? -1;
    if (idx < 0) throw new RayError(Err.NO_METHOD, 'Нет команды ' + obj.cls + '.' + method);
    await this.throttle();
    if (this.closed || this.ws?.readyState !== 1) throw new RayError(Err.DISCONNECTED, 'Нет связи с сервером');
    const id = this.nextCall++;
    return new Promise<T>((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new RayError(Err.TIMEOUT, 'Сервер не ответил на ' + obj.cls + '.' + method));
      }, this.callTimeoutMs);
      this.pending.set(id, { resolve, reject, timer });
      this.send([Pkt.CALL, id, obj.id, idx, args]);
    });
  }

  /** Не больше callsPerSecond вызовов за любую секунду: лишние ждут своей очереди. */
  async throttle(): Promise<void> {
    for (;;) {
      const now = Date.now();
      while (this.sent.length && now - this.sent[0] >= 1000) this.sent.shift();
      if (this.sent.length < this.callsPerSecond) { this.sent.push(now); return; }
      await sleep(1000 - (now - this.sent[0]) + 5);
    }
  }

  // ---------------- ожидание ----------------
  /**
   * Ждать, пока pred() не вернёт истинное значение (проверяется после каждого пакета сервера); вернуть его.
   * Таймаут — RayError('timeout'); разрыв связи — RayError('disconnected').
   */
  until<T>(pred: () => T, { timeout = 60_000, what = 'условия' }: { timeout?: number; what?: string } = {}): Promise<NonNullable<T>> {
    const now = pred();
    if (now) return Promise.resolve(now as NonNullable<T>);
    if (this.closed) return Promise.reject(new RayError(Err.DISCONNECTED, 'Нет связи с сервером'));
    return new Promise((resolve, reject) => {
      const w: Waiter = {
        check: () => {
          let v: T;
          try { v = pred(); } catch (e) { done(); reject(e as Error); return true; }
          if (!v) return false;
          done(); resolve(v as NonNullable<T>); return true;
        },
        reject: e => { done(); reject(e); },
      };
      const timer = setTimeout(() => w.reject(new RayError(Err.TIMEOUT, 'Не дождались ' + what + ' за ' + Math.round(timeout / 1000) + ' с')), timeout);
      const done = () => { clearTimeout(timer); this.waiters.delete(w); };
      this.waiters.add(w);
    });
  }

  checkWaiters(): void { for (const w of [...this.waiters]) w.check(); }

  // ---------------- пинг и закрытие ----------------
  startPing(): void {
    this.pongAt = Date.now();
    this.pinger = setInterval(() => {
      if (this.ws?.readyState !== 1) return;
      const now = Date.now();
      if (this.pingAt > this.pongAt && now - this.pingAt > DEAD_MS) {
        this.log('сервер не отвечает на пинг — закрываю соединение');
        this.ws.close();
        return;
      }
      this.pingAt = now;
      this.send([Pkt.PING, now]);
    }, PING_MS);
    (this.pinger as unknown as { unref?: () => void }).unref?.();
  }

  onClosed(code: number, reason: string): void {
    if (this.closed) return;
    this.closed = true;
    this.closeCode = code;
    this.closeReason = reason || this.kicked || '';
    if (this.pinger) clearInterval(this.pinger);
    const err = new RayError(Err.DISCONNECTED, this.kicked ? 'Сервер отключил бота: ' + this.kicked : 'Связь с сервером потеряна');
    for (const r of this.pending.values()) { clearTimeout(r.timer); r.reject(err); }
    this.pending.clear();
    for (const w of [...this.waiters]) w.reject(err);
    this.emit('close', code, this.closeReason);
    this.resolveDone({ code, reason: this.closeReason });
  }

  /** Закрыть соединение. Пилот остаётся в игре ещё ~2 минуты: новое соединение подхватит корабль как есть. */
  close(): Promise<{ code: number; reason: string }> {
    if (!this.closed) { try { this.ws?.close(1000, 'bye'); } catch { /* уже закрыто */ } }
    // если сервер не ответит на закрытие — считаем закрытым сами
    const t = setTimeout(() => this.onClosed(1000, 'bye'), 3000);
    (t as unknown as { unref?: () => void }).unref?.();
    return this.done;
  }

  // ---------------- объекты ----------------
  find<C extends RemoteObject = RemoteObject>(cls: string): C | null {
    for (const o of this.objects.values()) if (o.cls === cls) return o as C;
    return null;
  }
  all(cls: string): RemoteObject[] { return [...this.objects.values()].filter(o => o.cls === cls); }

  get lobby(): RemoteObject | null { return this.find('Lobby'); }
  get account(): RemoteObject<AccountState> | null { return this.find('Account'); }
  get pilot(): RemoteObject<PilotState> | null { return this.find('Pilot'); }
  /** Корабль, в котором сидит пилот (после пересадки или переоснащения объект Ship новый). */
  get ship(): RemoteObject<ShipState> | null {
    const id = this.pilot?.state.ship;
    return (id != null ? (this.objects.get(id) as RemoteObject<ShipState>) : null) || (this.all('Ship').at(-1) as RemoteObject<ShipState>) || null;
  }
  get cargo(): RemoteObject<InventoryState> | null {
    const id = this.ship?.state.cargo;
    return id != null ? (this.objects.get(id) as RemoteObject<InventoryState>) || null : null;
  }
  get modules(): RemoteObject<ModuleState>[] {
    return (this.ship?.state.modules || []).map(id => this.objects.get(id)).filter(Boolean) as RemoteObject<ModuleState>[];
  }
  get station(): RemoteObject<StationState> | null {
    const id = this.pilot?.state.station;
    return id != null ? (this.objects.get(id) as RemoteObject<StationState>) || null : null;
  }
  get hangar(): RemoteObject<InventoryState> | null {
    const id = this.station?.state.hangar;
    return id != null ? (this.objects.get(id) as RemoteObject<InventoryState>) || null : null;
  }
  /** На станции. */
  get docked(): boolean { return Boolean(this.pilot && !this.pilot.state.inSpace && this.station); }
  /** В космосе, и свой корабль уже в обзоре. */
  get inSpace(): boolean { return Boolean(this.pilot?.state.inSpace && this.me); }
  /** Свой корабль в обзоре. */
  get me(): ShipEntity | undefined {
    const id = this.ship?.state.entity;
    return id ? (this.view.get(id) as ShipEntity | undefined) : undefined;
  }
  get warping(): boolean { return this.me?.nav?.mode === Nav.WARP; }
  /** Небесные тела системы пилота: звезда, планеты, станции, пояса. */
  get celestials(): Celestial[] { return this.pilot?.state.system?.celestials || []; }
  celestial(id: string): Celestial | undefined { return this.celestials.find(c => c.id === id); }
  asteroids(): AsteroidEntity[] { return [...this.view.values()].filter(e => e.kind === 'asteroid' && !e.far) as AsteroidEntity[]; }
  ships(): ShipEntity[] { return [...this.view.values()].filter(e => e.kind === 'ship' && !e.far && e.id !== this.ship?.state.entity) as ShipEntity[]; }

  /**
   * Полёт клиента разошёлся с сервером (сумма не сошлась, пропал тик): весь обзор заново — Ship.resync. Сервер
   * разрешает это раз в 2 с; клиент делает это сам, звать руками не нужно.
   */
  resync(): void {
    const ship = this.ship;
    if (!ship?.state.entity || this.closed || Date.now() - this.resyncAt < 2000) return;
    this.resyncAt = Date.now();
    this.call(ship, 'resync').catch(() => { /* следующая попытка — на следующем тике */ });
  }

  /** Тип предмета из данных игры (HELLO): объём, у бура — yield и range, у корпуса — cargo… */
  type(id: string): TypeInfo | undefined {
    if (!this.types) this.types = new Map((this.info?.content?.type || []).map(t => [t.id, t]));
    return this.types.get(id);
  }
  typeName(id: string): string { const t = this.type(id); return t ? t.short || t.name : id; }

  /** Что-то в космосе по id: сущность обзора или небесное тело. */
  thing(id: string): (Entity | Celestial) | undefined { return this.view.get(id) || this.celestial(id); }
  /** Расстояние от своего корабля до поверхности цели, м (Infinity — нет корабля или цели). */
  distanceTo(target: string | { pos: Vec3; radius?: number }): number {
    const me = this.me, t = typeof target === 'string' ? this.thing(target) : target;
    return me && t ? surface(me, t) : Infinity;
  }
  /** Ближайшие: сущности обзора и небесные тела, по расстоянию. */
  nearest(kind?: string, limit = 10): Array<{ id: string; kind: string; name: string; distance: number; thing: Entity | Celestial }> {
    const me = this.me;
    if (!me) return [];
    const all: Array<Entity | Celestial> = [...[...this.view.values()].filter(e => !e.far), ...this.celestials];
    return all
      .filter(t => t.id !== me.id && (!kind || kind === 'all' || t.kind === kind))
      .map(t => ({ id: t.id, kind: t.kind, name: t.name, distance: surface(me, t), thing: t }))
      .sort((a, b) => a.distance - b.distance)
      .slice(0, limit);
  }

  /** Объём груза в инвентаре, м³. */
  volumeOf(inv: RemoteObject<InventoryState> | null): number {
    return (inv?.state.items || []).reduce((v, it) => v + (this.type(it.type)?.volume || 0) * it.qty, 0);
  }
  /** Заполненность трюма, 0…1. */
  cargoFill(): number {
    const cap = this.cargo?.state.capacity || this.ship?.state.stats?.cargo || 0;
    return cap > 0 ? this.volumeOf(this.cargo) / cap : 0;
  }
  /** Буры: модули, у типа которых есть yield. */
  drills(): RemoteObject<ModuleState>[] { return this.modules.filter(m => Boolean(this.type(m.state.type)?.yield)); }
  lockedTargets(): string[] { return (this.ship?.state.targets || []).filter(t => t.locked).map(t => t.id); }
  isLocked(id: string): boolean { return (this.ship?.state.targets || []).some(t => t.id === id && t.locked); }

  /** Домашняя станция пилота: станция его расы, а без расы — стартовая. */
  homeStation(): Celestial | undefined {
    const race = this.pilot?.state.race;
    const content = this.info?.content;
    const home = (race && content?.race.find(r => r.id === race)?.home) || (content?.setting.find(s => s.id === 'start')?.station as string | undefined);
    return home ? this.celestial(home) : this.celestials.find(c => c.kind === 'station');
  }

  // ---------------- вход ----------------
  /** Войти по ключу API (по умолчанию — из RAY_KEY). Дальше — enter(пилот). */
  async loginKey(key: string | undefined = env('RAY_KEY'), pilot?: string): Promise<{ account: AccountState; pilot: { id: string; name: string } | null }> {
    if (!key) throw new RayError(Err.BAD_REQUEST, 'Нет ключа API: задайте RAY_KEY (ключ делается в игре: Профиль → Ключи API)');
    await this.until(() => this.lobby, { what: 'лобби', timeout: 10_000 });
    return this.call(this.lobby!, 'loginKey', pilot ? { key, pilot } : { key });
  }

  /** Пилоты аккаунта (до 20: три бесплатно, остальные с подпиской; у ждущих — locked). */
  get pilots(): PilotCard[] { return this.account?.state.pilots || []; }

  /** Найти пилота аккаунта по id или имени (без учёта регистра); без аргумента — первый. */
  pickPilot(which?: string): PilotCard {
    const list = this.pilots;
    if (!list.length) throw new RayError(Err.NO_PILOT, 'В аккаунте нет пилотов — заведите пилота в игре');
    if (!which) return list.find(x => !x.locked) || list[0];
    const q = which.trim().toLowerCase();
    const p = list.find(x => x.id === which) || list.find(x => x.name.toLowerCase() === q);
    if (!p) throw new RayError(Err.NO_PILOT, 'Нет пилота «' + which + '»; в аккаунте: ' + list.map(x => x.name).join(', '));
    return p;
  }

  /** Войти пилотом (id или имя; без аргумента — RAY_PILOT, иначе первый) и дождаться его объектов. */
  async enter(which: string | undefined = env('RAY_PILOT')): Promise<PilotCard> {
    const p = this.pickPilot(which);
    if (this.pilot?.state.id !== p.id) {
      await this.call(this.account!, 'enter', { pilot: p.id });
      await this.until(() => this.pilot?.state.id === p.id && this.ship, { what: 'объектов пилота', timeout: 15_000 });
    }
    return p;
  }

  /** Выйти из пилота обратно к выбору (соединение остаётся). */
  leave(): Promise<boolean> { return this.call(this.account!, 'leave'); }

  // ---------------- приказы: обёртки над методами сервера ----------------
  shipOrThrow(): RemoteObject<ShipState> {
    const s = this.ship;
    if (!s) throw new RayError(Err.NO_SHIP, 'Нет корабля: сначала войдите пилотом');
    return s;
  }
  stationOrThrow(): RemoteObject<StationState> {
    const s = this.station;
    if (!s) throw new RayError(Err.IN_SPACE, 'Корабль не на станции');
    return s;
  }
  undock(): Promise<boolean> { return this.call(this.stationOrThrow(), 'undock'); }
  board(ship: string): Promise<{ ship: string }> { return this.call(this.stationOrThrow(), 'board', { ship }); }
  warpTo(target: string, distance = 0): Promise<boolean> { return this.call(this.shipOrThrow(), 'warpTo', { target, distance }); }
  approach(target: string): Promise<boolean> { return this.call(this.shipOrThrow(), 'approach', { target }); }
  orbit(target: string, range = 5000): Promise<boolean> { return this.call(this.shipOrThrow(), 'orbit', { target, range }); }
  keepAtRange(target: string, range = 10_000): Promise<boolean> { return this.call(this.shipOrThrow(), 'keepAtRange', { target, range }); }
  alignTo(target: string): Promise<boolean> { return this.call(this.shipOrThrow(), 'alignTo', { target }); }
  moveTo(point: Vec3): Promise<boolean> { return this.call(this.shipOrThrow(), 'moveTo', { point }); }
  setSpeed(fraction: number): Promise<boolean> { return this.call(this.shipOrThrow(), 'setSpeed', { fraction }); }
  stop(): Promise<boolean> { return this.call(this.shipOrThrow(), 'stop'); }
  /** Причалить: в дальности — сразу, близко — подлёт, далеко — варп и причаливание по прилёте. */
  dock(station: string): Promise<boolean> { return this.call(this.shipOrThrow(), 'dock', { station }); }
  lock(target: string): Promise<boolean> { return this.call(this.shipOrThrow(), 'lock', { target }); }
  unlock(target: string): Promise<boolean> { return this.call(this.shipOrThrow(), 'unlock', { target }); }
  activate(module: RemoteObject<ModuleState>, target?: string): Promise<boolean> { return this.call(module, 'activate', target ? { target } : {}); }
  deactivate(module: RemoteObject<ModuleState>): Promise<boolean> { return this.call(module, 'deactivate'); }
  /** Переложить стопки (все, если items не указаны) из одного инвентаря в другой — только на станции. */
  moveItems(from: RemoteObject<InventoryState>, to: RemoteObject<InventoryState>, items?: string[]): Promise<{ moved: number }> {
    return this.call(from, 'move', items ? { items, to: to.id } : { to: to.id });
  }
}
