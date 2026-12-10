// Протокол игры «Луч» (проект Ray): номера пакетов, коды ошибок, виды приказов и формы состояний объектов.
// Источник истины — код сервера игры (shared/protocol.js, server/objects.js, server/world.js); здесь — то же для TypeScript.
// Подробное описание с примерами: PROTOCOL.md в корне репозитория.

/** Виды пакетов: первый элемент JSON-массива. */
export const Pkt = {
  HELLO: 0, // S→C [0, schema, info]
  ADD: 1, // S→C [1, objId, classId, state]
  REMOVE: 2, // S→C [2, objId]
  EVENT: 3, // S→C [3, objId, eventIdx, data]
  CALL: 4, // C→S [4, callId, objId, rpcIdx, args]
  RESULT: 5, // S→C [5, callId, ok, value | {code, key, args, message, data}]
  TICK: 6, // S→C [6, tick, time, view]
  PING: 7, // в обе стороны [7, n] → [8, n]
  PONG: 8,
} as const;

/**
 * Коды ошибок, которыми сервер отвечает на вызов (RESULT с ok = 0): вид ошибки, по нему ветвится код бота.
 * Точнее — key (ключ словаря, например 'lock.range') и args; message — те же слова на языке соединения
 * (?lang=ru|en в адресе или Lobby.setLang). Словари — lang/ru.json и lang/en.json.
 */
export const Err = {
  BAD_REQUEST: 'bad_request',
  NO_OBJECT: 'no_object',
  NO_METHOD: 'no_method',
  TOO_FAST: 'too_fast',
  INTERNAL: 'internal',
  BAD_TOKEN: 'bad_token',
  LOGGED_IN: 'logged_in',
  REGISTER_LIMIT: 'register_limit',
  GOOGLE_OFF: 'google_off',
  GOOGLE_FAILED: 'google_failed',
  GOOGLE_UNKNOWN: 'google_unknown',
  GOOGLE_TAKEN: 'google_taken',
  GOOGLE_OTHER: 'google_other',
  BAD_KEY: 'bad_key',
  KEY_DENIED: 'key_denied',
  NO_KEY: 'no_key',
  KEYS_FULL: 'keys_full',
  NO_PILOT: 'no_pilot',
  PILOTS_FULL: 'pilots_full',
  /** пилот сверх бесплатных, а подписки нет: он ждёт, им не летает никто */
  PILOT_LOCKED: 'pilot_locked',
  BAD_NAME: 'bad_name',
  NAME_TAKEN: 'name_taken',
  BAD_RACE: 'bad_race',
  RACE_LOCKED: 'race_locked',
  RACE_CHOSEN: 'race_chosen',
  BAD_FACE: 'bad_face',
  DOCKED: 'docked',
  IN_SPACE: 'in_space',
  NO_TARGET: 'no_target',
  OUT_OF_RANGE: 'out_of_range',
  TOO_CLOSE: 'too_close',
  IN_WARP: 'in_warp',
  NOT_LOCKED: 'not_locked',
  TOO_MANY_TARGETS: 'too_many_targets',
  BUSY: 'busy',
  CARGO_FULL: 'cargo_full',
  NO_ITEM: 'no_item',
  NO_SHIP: 'no_ship',
  CANT_FIT: 'cant_fit',
  NOT_YET: 'not_yet',
  PASSIVE: 'passive',
  NO_CHEATS: 'no_cheats',
  NO_BOOK: 'no_book',
  NO_SKILL: 'no_skill',
  BAD_SKILL: 'bad_skill',
  BAD_ATTRS: 'bad_attrs',
  RESPEC_WAIT: 'respec_wait',
  NO_CLAN: 'no_clan',
  NOT_HERE: 'not_here',
  MISSION: 'mission',
  NO_MISSION: 'no_mission',
  NOT_DONE: 'not_done',
  NOT_SOLD: 'not_sold',
  NO_JETONS: 'no_jetons',
  // ошибки самого клиента (их нет на сервере)
  DISCONNECTED: 'disconnected',
  TIMEOUT: 'timeout',
} as const;

/** Сервер считает вызовы: не больше стольких в секунду на соединение, лишние получают too_fast. */
export const CALLS_PER_SECOND = 30;
/** Соединение, молчащее 25 с, сервер закрывает; клиент шлёт PING каждые 10 с. */
export const PING_MS = 10_000;
export const DEAD_MS = 25_000;

/** Режим полёта (nav.mode у корабля в обзоре). */
export const Nav = { STOP: 0, ALIGN: 1, APPROACH: 2, ORBIT: 3, KEEP: 4, WARP: 5, GOTO: 6 } as const;
export const NAV_NAMES = ['Стоп', 'Разгон', 'Сближение', 'Орбита', 'Дистанция', 'Варп', 'Курс'];

export type Vec3 = [number, number, number];

/** Класс из схемы HELLO: имена методов и событий, отсортированные; по сети ходят их номера. */
export interface ClassSchema { name: string; rpc: string[]; events: string[] }

/** info из HELLO: версия протокола, длина тика (с), время мира (с), данные игры (content). */
export interface HelloInfo {
  version: number;
  tick: number;
  time: number;
  google: string | null;
  /** Языки сообщений сервера и тот, что получило это соединение. */
  langs: string[];
  lang: string;
  content: GameContent;
}

/**
 * Сообщение игры: ключ словаря (lang/*.json), его параметры и слова на языке соединения.
 * Так приходят уведомления (Pilot 'notice') и причина отключения (Lobby 'kicked'). В args бывают вложенные
 * сообщения {key, args} — например, список навыков.
 */
export interface GameMessage { key: string; args: Record<string, unknown>; text: string }

/** Данные игры: расы, типы предметов, системы, планеты, станции, пояса, настройки. */
export interface GameContent {
  race: Array<{ id: string; name: string; home: string | null; hull: string | null; hidden?: boolean; [k: string]: unknown }>;
  type: TypeInfo[];
  system: Array<{ id: string; name: string; [k: string]: unknown }>;
  planet: Array<{ id: string; name: string; [k: string]: unknown }>;
  station: Array<{ id: string; name: string; system: string; [k: string]: unknown }>;
  belt: Array<{ id: string; name: string; system: string; ores?: Record<string, number>; [k: string]: unknown }>;
  setting: Array<{ id: string; [k: string]: unknown }>;
}

/** Тип предмета: руда (ore.*), модуль (mod.*), корпус (hull.*), книга навыка (book.* — только у сервера). */
export interface TypeInfo {
  id: string;
  cat: 'ore' | 'module' | 'hull' | 'book';
  name: string;
  short?: string;
  volume: number; // м³ за единицу
  // модуль
  slot?: string;
  active?: boolean;
  targeted?: boolean;
  cycle?: number; // с
  yield?: number; // бур: м³ руды за цикл
  range?: number; // м
  speedBonus?: number; // двигатель: прибавка к скорости, доля
  later?: string; // ещё не работает: чего ждёт
  race?: string;
  // корпус
  cargo?: number;
  maxSpeed?: number;
  lockRange?: number;
  [k: string]: unknown;
}

/** Приказ полёта корабля. */
export interface NavOrder {
  mode: number;
  target: string | null;
  range: number;
  dir: Vec3 | null;
  point: Vec3 | null;
  speed: number;
  warp: Record<string, unknown> | null;
}

/**
 * Корабль в обзоре (TICK). Свой корабль — тоже здесь, его id = Ship.state.entity. pos и vel клиент считает сам каждый
 * тик (ts/flight/mirror.js): сервер присылает корабль один раз, дальше — только повороты его курса.
 */
export interface ShipEntity {
  id: string;
  kind: 'ship';
  name: string; // имя пилота
  hull: string;
  radius: number;
  tau: number;
  pos: Vec3;
  vel: Vec3;
  vmax: number;
  nav: NavOrder;
  /** Дальше сетки (GRID) от своего корабля: клиент его считает (вокруг него летают видимые), но не видит. */
  far?: boolean;
}

/** Астероид в обзоре. qty — сколько единиц руды осталось. */
export interface AsteroidEntity {
  id: string;
  kind: 'asteroid';
  type: string;
  name: string;
  pos: Vec3;
  radius: number;
  qty: number;
  seed: number;
  belt: string;
  far?: boolean;
}

export type Entity = ShipEntity | AsteroidEntity;

/** Поворот курса корабля: [id, подшаг, с которого он действует (0…10), приказ, предельная скорость, τ]. */
export type CourseTurn = [string, number, NavOrder, number, number];

/**
 * Обзор за тик — в том порядке, в каком его прожил сервер (подробно — PROTOCOL.md, «Обзор и полёт»): reset — забыть всё,
 * дальше — всё целиком; gone — ушли из мира до полёта тика; mv — повороты курса; (полёт тика); remove — больше не
 * известны; add — новые целиком; key — корабли заново целиком; upd — руда астероидов; sum — время от времени: XOR
 * motionHash всех известных кораблей, чтобы клиент проверил, что летит как сервер. Пустые части не присылаются.
 */
export interface TickView {
  reset?: 1;
  gone?: string[];
  mv?: CourseTurn[];
  remove?: string[];
  add?: Entity[];
  key?: Array<Partial<ShipEntity> & { id: string }>;
  upd?: Array<{ id: string; qty: number }>;
  sum?: number;
}

/** Небесное тело системы (из Pilot.state.system.celestials): звезда, планета, станция, пояс. */
export interface Celestial {
  id: string;
  kind: 'star' | 'planet' | 'station' | 'belt';
  name: string;
  pos: Vec3;
  radius: number;
  color?: string;
  planetKind?: string;
  ring?: boolean;
  dock?: number; // станция: дальность причаливания от поверхности, м
  undock?: Vec3;
  planet?: string;
  race?: string;
  level?: number;
  count?: number; // пояс: сколько астероидов
}

export interface SystemView { id: string; name: string; security: number; region: string; celestials: Celestial[] }

export interface Link { kind: 'player' | 'bot'; name?: string }

/** Что делает пилот в игре: на станции, в варпе, копает, летит, стоит; трюм — [м³ в нём, м³ вмещает]. */
export interface PilotDoing { act: 'dock' | 'warp' | 'mine' | 'fly' | 'idle'; hold: [number, number] }

/** Пилот в списке аккаунта. */
export interface PilotCard {
  id: string;
  name: string;
  race: string | null;
  face: string | null;
  created: number;
  ship: string;
  where: string;
  online: boolean;
  /** кто им летает сейчас: браузеры игрока и боты (по именам ключей) */
  links: Link[];
  /** что он делает (только когда он в игре) — обновляется не чаще раза в 3 с */
  doing: PilotDoing | null;
  /** сверх бесплатных, а подписки нет: пилот ждёт, войти в него нельзя (Err.PILOT_LOCKED) */
  locked: boolean;
}

export interface AccountState {
  id: string;
  /** у бота (вход по ключу) всегда null */
  google: { email: string; name: string } | null;
  pilots: PilotCard[];
  /** мест под пилотов всего (20) */
  max: number;
  /** из них без подписки (3) */
  free: number;
  /** сколько пилотов можно иметь сейчас */
  limit: number;
  /** подписка: до какого времени (мс), null — нет */
  sub: { until: number } | null;
  last: string | null;
  keys: Array<{ id: string; name: string; created: number; used: number | null }>;
  maxKeys: number;
  bot: string | null; // имя ключа, если вошли по ключу API
}

export interface PilotState {
  id: string;
  name: string;
  race: string | null;
  face: string | null;
  created: number;
  links: Link[];
  system: SystemView;
  ship: number; // id объекта Ship
  station: number | null; // id объекта Station, когда пристыкован
  inSpace: boolean;
  cheats: boolean;
  skills: Record<string, number>;
  queue: Array<{ skill: string; level: number }>;
  clans: Record<string, { rating: number; jetons: number; n: number; declined: number }>;
  mission: Record<string, unknown> | null;
  [k: string]: unknown;
}

export interface ShipStats {
  maxSpeed: number;
  inertia: number;
  warpSpeed: number;
  lockTime: number;
  lockRange: number;
  maxTargets: number;
  cpu: number | null;
  power: number | null;
  yieldK: number;
  cargo: number;
}

export interface ShipState {
  id: string; // id корабля пилота (совпадает с id сущности в космосе)
  hull: string;
  name: string;
  entity: string | null; // id своего корабля в обзоре TICK; null — на станции
  cargo: number; // id объекта Inventory (трюм)
  modules: number[]; // id объектов Module
  targets: Array<{ id: string; locked: boolean; until: number }>;
  stats: ShipStats;
}

export interface ModuleState {
  type: string;
  slot: string;
  group: number;
  active: boolean;
  stopping: boolean;
  target: string | null;
  cycleStart: number;
  cycle: number;
}

export interface Item { id: string; type: string; qty: number }

export interface InventoryState { kind: 'cargo' | 'hangar'; capacity: number | null; items: Item[] }

export interface StationState {
  id: string; // id станции-небесного тела, например 'yarilo.st1'
  name: string;
  hangar: number; // id объекта Inventory (ангар)
  ships: Array<{ id: string; hull: string; name: string; fit: string[]; cargo: number }>;
}

/** Событие Pilot 'acted': приказ бота, о котором сервер говорит остальным соединениям пилота. */
export interface ActedEvent { by: string; cls: string; method: string; args: Record<string, unknown> }

/** Сопоставление имени класса и формы его состояния. */
export interface StateOf {
  Lobby: Record<string, never>;
  Account: AccountState;
  Pilot: PilotState;
  Ship: ShipState;
  Module: ModuleState;
  Inventory: InventoryState;
  Station: StationState;
}
export type ClassName = keyof StateOf;
