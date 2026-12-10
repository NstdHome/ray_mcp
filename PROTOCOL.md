# Протокол игры «Луч» для ботов

Описание сетевого протокола и объектной модели сервера игры «Луч» (проект Ray) — то, что нужно, чтобы написать
клиента с нуля на любом языке. Всё ниже взято из кода сервера (`shared/protocol.js`, `server/net.js`,
`server/objects.js`, `server/world.js`, `server/ws.js`); методы, которых там нет, здесь не описаны.
Версия протокола — **1** (`info.version` в HELLO).

Готовые клиенты: `ts/src/client.ts` (TypeScript) и `python/ray_mcp/client.py` (Python).

## Оглавление

1. [Соединение](#1-соединение)
2. [Пакеты](#2-пакеты)
3. [Схема: классы, методы, события](#3-схема-классы-методы-события)
4. [Вход: от соединения до корабля](#4-вход-от-соединения-до-корабля)
5. [Объекты](#5-объекты)
6. [Классы](#6-классы) — Lobby, Account, Pilot, Ship, Module, Inventory, Station
7. [Космос: TICK и обзор](#7-космос-tick-и-обзор)
8. [Время, тики и отложенные приказы](#8-время-тики-и-отложенные-приказы)
9. [Боты: ключи, «acted», несколько соединений на пилота](#9-боты-ключи-acted-несколько-соединений-на-пилота)
10. [Коды ошибок](#10-коды-ошибок)
11. [Пределы](#11-пределы)
12. [Пример сессии](#12-пример-сессии)
13. [Язык сообщений: ключи и словари](#13-язык-сообщений-ключи-и-словари)

---

## 1. Соединение

- WebSocket (RFC 6455) по адресу `ws://<сервер>/ws` (или `wss://` за TLS). Подпротоколов и сжатия нет.
- `?lang=ru` или `?lang=en` в адресе — язык, на котором сервер пишет ошибки и уведомления этому соединению
  (раздел 13). Без него и с другим языком — русский.
- Каждое сообщение — **текстовый кадр с одним JSON-массивом** (пакетом). Двоичные кадры сервер не шлёт.
- Сообщение клиента не длиннее **1 МиБ** — иначе сервер закрывает соединение с кодом 1009.
- Сервер раз в **25 с** шлёт кадр WebSocket PING и рвёт соединение, если за весь период от клиента не пришло ни
  одного байта. Любой клиент WebSocket отвечает на PING сам (PONG), этого достаточно; кроме того, можно слать
  пакет PING протокола (ниже) — браузер игры делает это раз в 10 с.
- Если клиент не читает, а у сервера скопилось больше 8 МиБ неотправленного, соединение обрывается.
- Неразборчивый JSON, не массив, пакет неизвестного вида или CALL без целого номера вызова — ответить не на что:
  сервер закрывает соединение с кодом **4002** `bad packet`.

## 2. Пакеты

Пакет — JSON-массив, первый элемент — вид.

| Вид | Направление | Форма | Смысл |
|---|---|---|---|
| 0 HELLO | S→C | `[0, schema, info]` | первый пакет: схема классов и данные игры |
| 1 ADD | S→C | `[1, objId, classId, state]` | появился сетевой объект |
| 2 REMOVE | S→C | `[2, objId]` | объект исчез |
| 3 EVENT | S→C | `[3, objId, eventIdx, data]` | событие объекта; `changed` несёт заплатку состояния |
| 4 CALL | C→S | `[4, callId, objId, rpcIdx, args]` | вызов метода объекта |
| 5 RESULT | S→C | `[5, callId, ok, value]` | ответ: `ok = 1` — `value` результат; `ok = 0` — `value = {code, key, args, message, data}` |
| 6 TICK | S→C | `[6, tick, time, view]` | раз в тик, только в космосе: что видит корабль |
| 7 PING | обе | `[7, n]` | сервер отвечает `[8, n]` |
| 8 PONG | обе | `[8, n]` | ответ на PING |

- `callId` выбирает клиент (любое число, уникальное среди ждущих ответа). На каждый CALL приходит ровно один
  RESULT — кроме неразборчивых пакетов (см. выше). Ответы могут прийти не по порядку (методы бывают асинхронными).
- `args` — объект (не массив). Не объект — сервер подставит `{}`.
- Ошибка: `code` — её вид (раздел 10), `key` и `args` — точная причина (ключ словаря и параметры, раздел 13),
  `message` — для человека, на языке соединения; `data` — необязательные подробности.

## 3. Схема: классы, методы, события

`schema` в HELLO — массив классов; **индекс в массиве — это `classId`** в ADD:

```json
[{"name":"Lobby","rpc":["loginGoogle","loginKey","loginToken","register","setLang"],"events":["kicked"]},
 {"name":"Pilot","rpc":["cheat","chooseRace","missionDecline","missionDone","missionDrop","missionTake","queueAdd",
   "queueClear","queueMove","queueRemove","readBook","rename","setAttrs","setFace","shopBuy"],"events":["acted","changed","notice"]},
 {"name":"Ship","rpc":["alignTo","approach","dock","fit","group","keepAtRange","lock","moveTo","orbit","setSpeed","stop",
   "unfit","unlock","warpTo"],"events":["changed"]},
 {"name":"Module","rpc":["activate","deactivate"],"events":["changed"]},
 {"name":"Inventory","rpc":["move"],"events":["changed"]},
 {"name":"Station","rpc":["board","undock"],"events":["changed"]},
 {"name":"Account","rpc":["createKey","createPilot","deletePilot","dropKey","enter","leave","linkGoogle","unlinkGoogle"],"events":["changed"]}]
```

Списки `rpc` и `events` отсортированы; по сети метод — это **индекс в `rpc` его класса** (`rpcIdx` в CALL), событие —
индекс в `events` (`eventIdx` в EVENT). Порядок классов и списки могут меняться между версиями сервера — **не
зашивайте числа**, берите их из схемы по именам. Пример: `Station.undock` — класс 5, метод 1 → `[4, 7, 9, 1, {}]`.

`info` в HELLO:

| Поле | Что |
|---|---|
| `version` | версия протокола (1) |
| `tick` | длина тика в секундах мира (1) |
| `time` | время мира, с |
| `google` | Client ID Google для входа браузера или `null` (ботам не нужно) |
| `langs` | языки сообщений сервера: `["ru", "en"]` |
| `lang` | язык, который получило это соединение |
| `content` | данные игры: `race`, `type`, `system`, `planet`, `station`, `belt`, `setting` (≈ 26 КБ) |

Полезное в `content`:

- `type[]` — все предметы: `{id, cat: 'ore'|'module'|'hull'|'book', name, short?, volume (м³ за штуку), …}`.
  Модули: `slot`, `active`, `targeted`, `cycle` (с), `yield` (бур: м³ за цикл), `range` (м), `speedBonus`, `power`,
  `cpu`, `later` (ещё не работает). Корпуса: `cargo`, `maxSpeed`, `lockRange`, `maxTargets`, `lockTime`, `slots`, …
  Например `ore.olivine` — 0,15 м³; `mod.drill` «Бур-1» — цикл 15 с, 30 м³, дальность 12 км.
- `race[]` — `{id, name, home (станция-дом), hull (корабль расы), …}`.
- `setting[]` — `{id:'start', system, station}` (где начинает пилот без расы), `{id:'starter', hull, fit}` (стартовый
  корабль), `{id:'rules', grid: 300000, warpMin: 150000, approach: 50, warpAlign, warpCone, warpExit, warpBrake}`.

## 4. Вход: от соединения до корабля

```
клиент                                  сервер
  ── WebSocket /ws ──────────────────────▶
  ◀──────────────────── HELLO [0, schema, info]
  ◀──────────────────── ADD Lobby  [1, id, 0, {}]
  CALL Lobby.loginKey {key} ─────────────▶
  ◀──────────────────── ADD Account
  ◀──────────────────── RESULT {account, pilot: null}
  CALL Account.enter {pilot} ────────────▶
  ◀──────────────────── ADD Inventory (трюм), ADD Module ×N, ADD Ship,
                        [на станции: ADD Inventory (ангар), ADD Station], ADD Pilot (последним)
  ◀──────────────────── EVENT Pilot.changed {links}, EVENT Account.changed
  ◀──────────────────── RESULT {pilot: {id, name}}
  [в космосе: ◀── TICK с полным обзором, дальше TICK раз в секунду]
```

- Все объекты пилота приходят **до** RESULT вызова `enter`: получив ответ, клиент уже знает корабль и модули.
- Дети приходят раньше родителя: когда приходит Ship, его трюм и модули уже есть; Pilot — последним.
- `loginKey({key, pilot})` с `pilot` сразу входит пилотом (тогда `pilot` в ответе — `{id, name}`).
- Ключ API берётся в игре: **Профиль → Ключи API**; он показывается один раз. Вид — `ray_` + base64url.
- Браузер игрока входит иначе (`register` / `loginToken` / `loginGoogle`); ботам это не нужно.

## 5. Объекты

- `objId` — целое, выдаёт сервер; **одно и то же на всех соединениях** одного пилота (у браузера игрока и у бота
  корабль — один объект с одним id).
- ADD несёт полное состояние; дальше EVENT `changed` несёт **заплатку**: поля, которые надо заменить (не глубокое
  слияние — пришедшее поле заменяется целиком, например весь массив `targets`).
- REMOVE удаляет объект **вместе с детьми** (сервер присылает REMOVE и для каждого ребёнка, детей — первыми).
- Объекты корабля пересоздаются при пересадке (`Station.board`) и смене оснастки (`Ship.fit`/`unfit`): сначала
  ADD новых (трюм, модули, корабль), потом REMOVE старых, затем `Pilot.changed {ship: <новый id>}`.
- Вызов объекта, которого уже нет у этого соединения, получает ошибку `no_object`.

## 6. Классы

Ниже: состояние (`state` в ADD), методы (аргументы → результат) и события. «В тик» — действие исполнится на
следующем тике (раздел 8). Ошибки — коды из раздела 10.

### Lobby

Корень соединения; `classId` 0. Состояние `{}`.

| Метод | Аргументы | Результат | Ошибки |
|---|---|---|---|
| `loginKey` | `{key, pilot?}` | `{account, pilot: {id, name} \| null}` | `logged_in`, `bad_key` |
| `loginToken` | `{token, pilot?}` | то же | `logged_in`, `bad_token` |
| `loginGoogle` | `{credential, create?, pilot?}` | `{token, account, pilot}` | `google_*`, `register_limit` |
| `register` | `{race?, own?, face?}` | `{token, account, pilot: {id, name, race}}` | `logged_in`, `bad_race`, `race_locked`, `bad_face`, `bad_attrs`, `register_limit` |
| `setLang` | `{lang}` | `{lang}` — какой язык получило соединение (незнакомый — `ru`) | — |

События: `kicked {key, args, text}` — сервер отключает это соединение (`kicked.links` — пилота открыли больше 4 раз;
`kicked.key` — ключ удалён); следом соединение закрывается с кодом **4001** `kicked`.

### Account

Аккаунт игрока; появляется после входа.

Состояние:

```js
{ id, google: {email, name} | null,   // у бота (вход по ключу) всегда null: почта владельца ботам не видна
  pilots: [{ id, name, race, face, created, ship /* название корпуса */, where /* «Литейня Долы» или «в космосе · Ярило» */,
             online, links: [{kind: 'player'} | {kind: 'bot', name}],
             doing: { act: 'dock'|'warp'|'mine'|'fly'|'idle', hold: [м³ в трюме, м³ вмещает] } | null,   // только в игре
             locked /* сверх бесплатных без подписки: пилот ждёт, войти нельзя */ }],
  max: 20 /* мест всего */, free: 3 /* без подписки */, limit /* сколько пилотов можно сейчас */,
  sub: {until} | null /* подписка до (мс) */, last /* id последнего пилота */,
  keys: [{id, name, created, used}] /* боту — [] */, maxKeys: 5, bot /* имя ключа, если вошли по ключу, иначе null */ }
```

Мест под пилотов 20: три бесплатно, остальные — с подпиской. Кончилась подписка — пилоты сверх трёх никуда не
деваются, но ждут (`locked: true`): войти в них нельзя (`pilot_locked`), пока подписка не вернётся. Каким пилотом
лететь, бот решает сам; один ключ может вести сколько угодно пилотов аккаунта — каждого своим соединением.

| Метод | Аргументы | Результат | Ошибки | Боту |
|---|---|---|---|---|
| `enter` | `{pilot}` (id) | `{pilot: {id, name}}` | `no_pilot`, `pilot_locked` | да |
| `leave` | — | `true` | — | да |
| `createPilot` | `{race?, own?, face?}` | `{pilot: карточка}` | `pilots_full`, … | `key_denied` |
| `deletePilot` | `{pilot, name}` | `true` | `bad_name`, `busy` | `key_denied` |
| `createKey` | `{name}` | `{key, id, name, created, used}` | `keys_full` | `key_denied` |
| `dropKey` | `{id}` | `true` | `no_key` | `key_denied` |
| `linkGoogle` | `{credential}` | `{email, name}` | `google_*` | `key_denied` |
| `unlinkGoogle` | — | `true` | — | `key_denied` |

`enter` из другого пилота сначала выходит из него (его объекты получают REMOVE). События: `changed` — карточки
пилотов (кто онлайн, `links`, `doing` — не чаще раза в 3 с), ключи, подписка.

### Pilot

Пилот; приходит последним при входе. Все вызовы бота сообщаются другим соединениям пилота (раздел 9).

Состояние (главное для ботов):

```js
{ id, name, race /* 'earth'|'water'|'fire'|'air'|null */, face, created, google: true | false /* привязан ли Google к аккаунту */,
  links: [...],                       // кто сейчас управляет: игроки и боты
  system: { id, name, security, region, celestials: [...] },   // небесные тела системы, раздел 7
  ship,                               // objId объекта Ship
  station,                            // objId объекта Station на станции, null в космосе
  inSpace,                            // true — в космосе
  cheats,                             // разрешены ли читы на сервере
  attrs, own, free, respecAt, skills, part, queue, trainAt, recent, books, now,   // навыки
  clans, mission }                    // кланы и задание агента
```

| Метод | Аргументы | Результат |
|---|---|---|
| `cheat` | `{cmd}` — «помощь», «модуль бур 2», «руда сидерит 2600», … | `{text}` (`no_cheats`, если выключены) |
| `chooseRace` | `{race, face?}` — один раз, на станции | `{race}` |
| `rename` | `{name}` | `{name}` |
| `setFace` | `{face}` | `{face}` |
| `setAttrs` | `{own}` | `{free}` |
| `queueAdd` | `{skill, level?, front?}` | `{added}` |
| `queueRemove` | `{index}` | `{removed}` |
| `queueMove` | `{from, to}` | `true` |
| `queueClear` | — | `true` |
| `readBook` | `{skill}` | `{skill}` |
| `missionTake` | `{clan, level}` — на станции клана | `{mission}` |
| `missionDecline` | `{clan, level}` | `{free, rating}` |
| `missionDone` | — | `{jetons, rating}` |
| `missionDrop` | — | `{rating}` |
| `shopBuy` | `{clan, type, qty?}` | `{jetons}` |

События:

- `changed` — заплатка состояния (`station`/`inSpace` при выходе и причаливании, `links`, `ship`, навыки, кланы…).
- `notice {key, args, text}` — сообщение игры пилоту (раздел 13): `notice.warp_to` «Варп: Дола — Пояс 1»,
  `notice.docked` «Вы причалили: Литейня Долы», `notice.module_stopped` «Бур: рудный трюм полон» (`args.why.key` —
  `stop.hold_full`, `stop.depleted`, `stop.target_lost`…), `notice.target_lost`, `notice.lock_first`. **Это
  единственный способ узнать, что приказ, принятый сервером, не сработал на тике** (раздел 8). Ветвитесь по `key`,
  не по тексту: текст зависит от языка соединения.
- `acted {by, cls, method, args}` — бот с ключом `by` вызвал `cls.method(args)` этого пилота (раздел 9).

### Ship

Корабль, в котором сидит пилот.

```js
{ id /* id корабля, 's…'; он же id сущности в космосе */, hull /* 'hull.klest' */, name /* «Клёст» */,
  entity /* id своей сущности в обзоре TICK; null на станции */, cargo /* objId трюма (Inventory) */,
  modules /* [objId модулей] в порядке оснастки */, targets: [{id, locked, until}],
  stats: { maxSpeed, inertia, warpSpeed, lockTime, lockRange, maxTargets, cpu, power, yieldK, cargo } }
```

`stats` — корпус с навыками пилота (у стартового «Клёста»: захват 30 км за ~1,9 с, до 3 целей, трюм 450 м³).

Приказы полёта (все → `true`; только в космосе, иначе `docked`; не в варпе, иначе `in_warp`). Цель (`target`) — id
сущности, которую корабль видит (астероид, корабль), или небесного тела системы (станция, пояс, планета, звезда);
иначе `no_target`. Новый приказ полёта отменяет прежний, а с ним и отложенный варп или причаливание.

| Метод | Аргументы | Что делает |
|---|---|---|
| `approach` | `{target}` | лететь к цели и встать в `rules.approach` (50 м) от поверхности |
| `orbit` | `{target, range = 5000}` | орбита; `range` 0…200 000 м |
| `keepAtRange` | `{target, range = 10000}` | держать дистанцию; 0…200 000 м |
| `alignTo` | `{target}` | разгон в сторону цели |
| `moveTo` | `{point: [x, y, z]}` | лететь в точку не дальше `grid` (300 км), иначе `out_of_range`; кривая точка — `bad_request` |
| `stop` | — | стоп |
| `setSpeed` | `{fraction}` | доля максимальной скорости 0…1 (не в варпе) |
| `warpTo` | `{target, distance = 0}` | варп: разгон и поворот (`nav.mode` ALIGN), потом варп (WARP); выйти на `distance` (0…100 000 м) раньше. Ближе `warpMin` (150 км) — `too_close` |
| `dock` | `{station}` (**не** `target`) | причалить: в дальности (`dock` у станции, 2,5 км) — на ближайшем тике; ближе 150 км — подлёт; дальше — варп и причаливание по прилёте. Не станция — `no_target` |
| `resync` | — | весь обзор заново: следующий TICK придёт с `reset` (раздел 7). Не чаще раза в 2 с, иначе `too_fast`. Клиенты этого репозитория зовут его сами, когда их полёт разошёлся с сервером |

Захват:

| Метод | Аргументы | Результат и ошибки |
|---|---|---|
| `lock` | `{target}` | `true`; через `stats.lockTime` секунд `changed {targets}` с `locked: true`. Ошибки: `no_target` (не астероид и не корабль), `too_many_targets`, `out_of_range` (дальше `lockRange`). Уже захвачена — `true` |
| `unlock` | `{target}` | `true` (в тик; модули по этой цели выключаются) |

Цель теряется сама, если ушла дальше `lockRange` или исчезла (модули по ней встают с сообщением).

Оснастка (только на станции, иначе `in_space`):

| Метод | Аргументы | Результат | Ошибки |
|---|---|---|---|
| `fit` | `{type}` — модуль из ангара (иначе из трюма) | `{index}` | `no_item`, `no_skill`, `cant_fit`, `bad_request` |
| `unfit` | `{index}` — в ангар | `{type}` | `cant_fit`, `cargo_full`, `bad_request` |
| `group` | `{modules: [index…], together}` — клавиши модулей | `true` | `bad_request` |

События: `changed` — `entity` (выход/причаливание), `targets`, `stats`.

### Module

Модуль на корабле. Состояние:

```js
{ type /* 'mod.drill' */, slot /* 'big'|'medium'|'small' */, group, active, stopping /* выключится в конце цикла */,
  target /* id цели или null */, cycleStart /* время мира начала цикла, с */, cycle /* длина цикла, с */ }
```

| Метод | Аргументы | Результат | Ошибки сразу |
|---|---|---|---|
| `activate` | `{target}` — для наводимых (бур) | `true`; в тик `changed {active: true, …}` | `docked`, `in_warp`, `passive`, `not_yet`, `no_skill`, `no_target` (бур — только по астероиду), `not_locked`, `out_of_range` |
| `deactivate` | — | `true`; `stopping: true`, выключится в конце цикла | `docked` |

`activate` включённого модуля — `true` (а выключающийся снова работает). Бур в конце каждого цикла кладёт руду в трюм
(`Inventory.changed`) и сам встаёт с сообщением «Бур: рудный трюм полон», «Бур: астероид выработан», «Бур: цель
потеряна», «Бур: астероид вне дальности». Цикл, который заполняет трюм, короче. Начало варпа и причаливание
выключают все модули.

### Inventory

Трюм корабля или ангар станции.

```js
{ kind: 'cargo' | 'hangar', capacity /* м³; у ангара null — без предела */, items: [{ id /* стопки */, type, qty }] }
```

| Метод | Аргументы | Результат | Ошибки |
|---|---|---|---|
| `move` | `{items?: [id стопок] (без — все), to: objId другого Inventory}` | `{moved}` — сколько штук переложено | `no_object` (нет такого склада), `in_space` (только на станции), `cargo_full` (ничего не поместилось) |

Объём груза = Σ `qty × type.volume`. Событие `changed` — новое `items` (и `capacity`).

### Station

Есть, пока пилот на станции.

```js
{ id /* 'yarilo.st1' — id небесного тела */, name, hangar /* objId ангара */,
  ships: [{ id, hull, name, fit: [типы модулей], cargo /* м³ в трюме */ }]   // другие корабли пилота здесь }
```

| Метод | Аргументы | Результат | Ошибки |
|---|---|---|---|
| `undock` | — | `true`; в тик — REMOVE Station и ангара, `Pilot.changed {station: null, inSpace: true}`, `Ship.changed {entity, targets: []}`, затем TICK | `in_space` |
| `board` | `{ship}` — id корабля из `ships` | `{ship}` | `no_ship`, `no_skill` |

Причаливание (по `Ship.dock`) приходит так: ADD ангара, ADD Station, `Pilot.changed {station, inSpace: false}`,
`Ship.changed {entity: null, targets: []}`, `notice «Вы причалили: …»`; TICK больше не приходят.

## 7. Космос: TICK и обзор

`[6, tick, time, view]` приходит раз в тик **только когда корабль в космосе**.

**Полёт клиент считает сам.** Сервер присылает корабль один раз — место, скорость, приказ, предельную скорость, τ, —
а дальше только то, что поворачивает его курс: новый приказ, начало варпа, новую предельную скорость. Между ними
клиент ведёт каждый известный ему корабль теми же подшагами, что сервер (10 подшагов на тик), и получает те же числа
до последнего бита. Корабль на орбите сколько угодно долго не стоит ни байта. Как считать — код игры: файлы
`ts/flight/detmath.js`, `motion.js` и `mirror.js` этого репозитория — копии файлов игры, а `python/ray_mcp/flight.py` —
их перевод на Python (проверка `tests/flight.test.mjs` сравнивает их до бита). Пишете клиент на другом языке —
переведите эти три файла; главное — свой `exp` (как в fdlibm, а не системный), корень и четыре действия, порядок
действий в формулах как в игре, и числа из JSON — сразу в double.

`view` — части в том порядке, в каком тик прожил сервер; пустые части не присылаются:

```js
{ reset:  1,                           // забыть всё: дальше — весь обзор целиком (первый тик, вход, resync)
  gone:   [id…],                       // ушли из мира до полёта тика (пилот вышел)
  mv:     [[id, at, nav, vmax, tau]…], // поворот курса: с подшага at (0 — начало тика, 10 — конец) — этот приказ
  // ← здесь клиент летит тик: 10 подшагов, повороты курса — в свои подшаги
  remove: [id…],                       // больше не известны (причалил, выработан, ушёл из обзора)
  add:    [полная сущность…],          // новые — какими они стали к концу тика
  key:    [{id, …}…],                  // корабли заново целиком (их полёт опирался на то, чего пилот не знал)
  upd:    [{id, qty}…],                // руда астероидов
  sum:    число }                      // раз в 5 тиков: XOR motionHash всех известных кораблей — проверка
```

Обзор — корабли и астероиды в радиусе `grid` (300 км) от своего корабля, и ещё корабли, вокруг которых летают
видимые (цели их приказов): их клиент тоже ведёт, но они дальше `grid` — в клиентах этого репозитория у них `far: true`,
в `ships()`, `asteroids()` и `nearest()` их нет. Небесных тел в TICK нет — они в `Pilot.state.system.celestials`.

**Проверка.** `sum` — 32-битное число: XOR по всем известным кораблям хэша FNV-1a от id (по 16-битным символам) и
от битов `pos` и `vel` (float64, little-endian, −0 считается как 0). Не сошлась сумма, пропал тик (`time` не на 1
больше прошлого) или пришли разности без начала — клиент потерял нить: зовите `Ship.resync`, следующий тик придёт с
`reset`. В клиентах этого репозитория это делается само; `sums` и `lost` — сколько сумм сошлось и сколько раз
пришлось брать обзор заново (должно быть 0).

Сущности:

```js
// корабль
{ kind: 'ship', id, name /* имя пилота */, hull, radius, tau, pos: [x, y, z], vel: [x, y, z], vmax,
  nav: { mode, target, range, dir, point, speed, warp } }
// астероид
{ kind: 'asteroid', id /* 'a12' */, type /* 'ore.olivine' */, name /* «Оливин» */, pos, radius, qty /* штук руды */, seed, belt }
```

`nav.mode`: 0 STOP, 1 ALIGN (разгон, в т. ч. перед варпом), 2 APPROACH, 3 ORBIT, 4 KEEP, 5 WARP, 6 GOTO.
Свой корабль — сущность с `id = Ship.state.entity`. Координаты в метрах, скорость в м/с.

Расстояния в игре меряют **между поверхностями**: `|pos₁ − pos₂| − radius₁ − radius₂` (дальность захвата, бура,
причаливания, `warpMin`).

**Важно:** при причаливании сервер не присылает `remove` для обзора — клиент сам очищает обзор, когда
`Ship.entity` стал `null`. При новом входе пилотом, который уже в космосе, приходит TICK с `reset` и полным обзором.

Небесные тела (`Pilot.state.system.celestials`):

```js
{ id /* 'yarilo.st1' */, kind: 'star'|'planet'|'station'|'belt', name, pos, radius,
  color?, planetKind?, ring?,      // звезда, планета
  dock?, undock?, race?, level?,   // станция: дальность причаливания (м), направление выхода, раса, уровень
  planet?, count? }                // пояс: у какой планеты, сколько астероидов
```

В системе «Ярило» 14 тел: звезда, планеты, станции `yarilo.st1…st5`, пояса `yarilo.b1…b4`. Астероиды пояса лежат
в пределах ~40 км от его точки выхода из варпа; выработанный астероид вырастает снова через 10 минут.

## 8. Время, тики и отложенные приказы

- Тик — 1 секунда мира. За тик: исполняются приказы, двигаются корабли, идут захваты и циклы модулей, причаливание,
  затем каждому кораблю в космосе — TICK.
- Сервер **проверяет приказ сразу** (и отвечает ошибкой, если нельзя), а **исполняет на следующем тике**. RESULT `true`
  значит «принято», не «сделано». Подтверждение — событие (`Ship.changed`, `Module.changed`, `Pilot.changed`) или TICK.
- Если к тику обстановка изменилась (цель исчезла, захват сорвался), приказ тихо не исполняется, а пилот получает
  `notice` (`notice.target_lost`, `notice.lock_first`, `notice.out_of_range`). Ботам нужно слушать `notice`.
- Варп: `warpTo` → `nav.mode` ALIGN, корабль разгоняется и поворачивает (несколько секунд), потом WARP (сообщение
  «Варп: …»), по прилёте — обычный режим.

## 9. Боты: ключи, «acted», несколько соединений на пилота

- Бот входит по ключу API (`Lobby.loginKey`). Он управляет пилотами аккаунта, но не делами аккаунта: новые
  пилоты, удаление, ключи, Google — `key_denied`. В `Account.state` у бота `keys: []` и `bot: <имя ключа>`.
- Пилотом могут управлять **до 4 соединений** сразу (браузеры игрока и боты): у всех одни и те же объекты, все видят
  одни события и TICK. Пятое соединение вытесняет самое старое (`Lobby.kicked`, затем закрытие 4001).
- `links` в `Pilot.state` и в карточках аккаунта — кто сейчас управляет: `{kind: 'player'}` или `{kind: 'bot', name}`.
- Каждый **успешный** вызов бота у Pilot, Ship, Module, Inventory или Station сообщается остальным соединениям пилота
  событием `Pilot.acted {by: <имя ключа>, cls, method, args}` — игрок видит, что делает бот.
- Удалили ключ — все боты на нём получают `kicked {key: 'kicked.key', …}` и отключаются.
- Соединение оборвалось — пилот остаётся в игре ещё **2 минуты** (корабль летит, буры работают); вошедший снова
  тем же пилотом получает тот же корабль. Дольше — пилот выходит из игры: корабль пропадает из космоса и при следующем входе появляется на том же месте.
- Частота вызовов ограничена на соединение: 30 в секунду (раздел 11).

## 10. Коды ошибок

`RESULT [5, callId, 0, {code, key, args, message, data?}]`. `code` — вид ошибки (таблица ниже); `key` — точная
причина (`lock.range`, `module.need_skills`, … — раздел 13).

| Код | Когда |
|---|---|
| `bad_request` | неверные аргументы |
| `no_object` | объекта нет у этого соединения; `Inventory.move` в чужой склад |
| `no_method` | нет метода с таким индексом |
| `too_fast` | больше 30 вызовов за секунду |
| `internal` | ошибка сервера |
| `bad_token`, `logged_in`, `register_limit` | вход браузера; уже вошли; слишком много новых пилотов с адреса |
| `google_off`, `google_failed`, `google_unknown`, `google_taken`, `google_other` | вход и привязка Google |
| `bad_key` | ключ API не подошёл |
| `key_denied` | по ключу API так нельзя (дела аккаунта) |
| `no_key`, `keys_full` | нет такого ключа; ключей уже 5 |
| `no_pilot`, `pilots_full` | нет такого пилота в аккаунте; мест больше нет (3 без подписки, 20 с ней) |
| `pilot_locked` | пилот сверх бесплатных, а подписки нет: он ждёт |
| `bad_name`, `name_taken` | имя пилота |
| `bad_race`, `race_locked`, `race_chosen`, `bad_face` | раса и портрет |
| `docked` | корабль на станции, а приказ — для космоса |
| `in_space` | корабль в космосе, а действие — для станции (или уже в космосе) |
| `no_target` | цели нет (не видна, не та) |
| `out_of_range` | дальше дальности (захват, бур, точка курса) |
| `too_close` | слишком близко для варпа (< 150 км) |
| `in_warp` | в варпе приказы полёта и модули не принимаются |
| `not_locked` | цель не захвачена |
| `too_many_targets` | захвачено максимум целей |
| `busy` | пилот в игре (удаление) |
| `cargo_full` | не поместилось |
| `no_item` | нет предмета |
| `no_ship`, `cant_fit`, `not_yet`, `passive` | пересадка, оснастка, модуль ещё не работает, модуль пассивный |
| `no_cheats`, `no_book` | читы выключены; навык не открыт книгой |
| `no_skill`, `bad_skill`, `bad_attrs`, `respec_wait` | навыки и атрибуты |
| `no_clan`, `not_here`, `mission`, `no_mission`, `not_done`, `not_sold`, `no_jetons` | кланы, задания, магазины |

Клиенты в этом репозитории добавляют свои: `disconnected` (связь потеряна) и `timeout` (нет ответа или условия).

## 11. Пределы

| Что | Предел |
|---|---|
| Вызовы | 30 в секунду на соединение (окно в 1 с от первого вызова), лишние — `too_fast` |
| Сообщение клиента | 1 МиБ |
| Тишина клиента | сервер рвёт соединение, если ничего не пришло за 25–50 с |
| Неотправленное сервером | 8 МиБ, дальше обрыв |
| Соединений на пилота | 4 (пятое вытесняет старое: `kicked`, код 4001) |
| Ожидание пилота после обрыва | 120 с |
| Пилотов в аккаунте / ключей | 3 без подписки, 20 с ней / 5; имя ключа — до 40 символов |
| `Ship.resync` | раз в 2 с |
| Новых пилотов с одного адреса | 20 в час |
| `moveTo` | не дальше 300 км |
| `orbit`, `keepAtRange` | 0…200 км |
| `warpTo` | цель дальше 150 км; `distance` 0…100 км |
| Обзор | 300 км |

## 12. Пример сессии

Настоящий обмен бота с сервером в памяти (ключ заменён на `ray_…`, длинное сокращено «…»). Бот на станции:
вход, попытка захвата на станции, выход в космос.

```text
S→C [0, [{"name":"Lobby",…},{"name":"Pilot",…},{"name":"Ship",…},{"name":"Module",…},{"name":"Inventory",…},
         {"name":"Station",…},{"name":"Account",…}], {"version":1,"tick":1,"time":0,"google":null,"content":{…}}]
S→C [1,11,0,{}]                                                        Lobby
C→S [4,1,11,1,{"key":"ray_…"}]                                         Lobby.loginKey
S→C [1,12,6,{"id":"aefee3278b812","google":null,"pilots":[{"id":"p3182bd365702","name":"Клёст-290","race":null,
       "face":null,"created":1796861333780,"ship":"Клёст","where":"Литейня Долы","online":true,
       "links":[{"kind":"player"}],"doing":{"act":"dock","hold":[0,450]},"locked":false}],"max":20,"free":3,"limit":3,
       "sub":null,"last":"p3182bd365702","keys":[],"maxKeys":5,"bot":"шахтёр"}]   Account
S→C [5,1,1,{"account":{…},"pilot":null}]
C→S [4,2,12,4,{"pilot":"p3182bd365702"}]                               Account.enter
S→C [1,3,4,{"kind":"cargo","capacity":450,"items":[]}]                 Inventory (трюм)
S→C [1,4,3,{"type":"mod.drill","slot":"big","group":1,"active":false,"stopping":false,"target":null,
       "cycleStart":0,"cycle":15}]                                     Module
S→C [1,5,3,{"type":"mod.drill",…}]                                     Module
S→C [1,6,3,{"type":"mod.afterburner","slot":"medium","group":2,…,"cycle":10}]   Module
S→C [1,7,2,{"id":"s01b186e688d2","hull":"hull.klest","name":"Клёст","entity":null,"cargo":3,"modules":[4,5,6],
       "targets":[],"stats":{"maxSpeed":278.512,"inertia":2.688,"warpSpeed":0.15,"lockTime":1.9,"lockRange":30000,
       "maxTargets":3,"cpu":100,"power":60,"yieldK":1.1,"cargo":450}}]  Ship
S→C [1,8,4,{"kind":"hangar","capacity":null,"items":[]}]               Inventory (ангар)
S→C [1,9,5,{"id":"yarilo.st1","name":"Литейня Долы","hangar":8,"ships":[]}]     Station
S→C [1,10,1,{"id":"p3182bd365702","name":"Клёст-290","race":null,…,"links":[{"kind":"player"},
       {"kind":"bot","name":"шахтёр"}],"ship":7,"station":9,"inSpace":false,"cheats":true,…,
       "system":{"id":"yarilo","name":"Ярило","security":0.9,"region":"Окраина","celestials":[…14]}}]   Pilot
S→C [3,10,1,{"links":[{"kind":"player"},{"kind":"bot","name":"шахтёр"}]}]       Pilot.changed
S→C [3,12,0,{…}]                                                       Account.changed
S→C [5,2,1,{"pilot":{"id":"p3182bd365702","name":"Клёст-290"}}]
C→S [4,3,7,6,{"target":"a1"}]                                          Ship.lock
S→C [5,3,0,{"code":"docked","key":"ship.docked","args":{},"message":"Корабль на станции"}]
C→S [4,4,9,1,{}]                                                       Station.undock
S→C [5,4,1,true]
S→C [2,8]                                                              ангар исчез
S→C [2,9]                                                              станция исчезла
S→C [3,10,1,{"station":null,"inSpace":true}]                           Pilot.changed
S→C [3,7,0,{"entity":"s01b186e688d2","targets":[]}]                    Ship.changed
S→C [6,1,1,{"reset":1,"add":[{"kind":"ship","name":"Клёст-290","hull":"hull.klest","radius":40,
       "tau":3.4943999999999997,"id":"s01b186e688d2","pos":[-136197509581.67496,-1475978010.6830814,78087813955.7499],
       "vel":[-66.73679979849932,8.130222870985403,-183.35785049303453],"vmax":278.512,
       "nav":{"mode":0,"target":null,"range":0,"dir":null,"point":null,"speed":1,"warp":null}}]}]
                                                                       первый TICK: свой корабль, весь обзор
S→C [6,2,2,{}]                                                         корабль летит, слать нечего
C→S [4,5,7,8,{"target":"yarilo.st1","range":5000}]                     Ship.orbit
S→C [5,5,1,true]
S→C [6,3,3,{"mv":[["s01b186e688d2",0,{"mode":3,"target":"yarilo.st1","range":5000,"dir":null,"point":null,
       "speed":1,"warp":null},278.512,3.4943999999999997]]}]           поворот курса с начала тика
S→C [6,4,4,{}]
S→C [6,5,5,{"sum":3305536393}]                                         проверка: клиент считает свою и сравнивает
```

Дальше — как у шахтёра (`ts/examples/miner.ts`): `Ship.warpTo {target: 'yarilo.b1'}` → через ~9 с «Варп: Дола —
Пояс 1» → ~15 с полёта (в TICK — ни байта: варп клиент ведёт сам) → в TICK `add` приходят астероиды пояса →
`Ship.lock {target: 'a9'}` → через 2 с
`Ship.changed {targets: [{id: 'a9', locked: true, …}]}` → `Module.activate {target: 'a9'}` у каждого бура → каждые
15 с `Inventory.changed` трюма → `Ship.dock {station: 'yarilo.st1'}` → варп → причаливание →
`Inventory.move {to: <ангар>}` → `{moved: 880}`.

## 13. Язык сообщений: ключи и словари

Сервер не шлёт готовых фраз без ключа: у каждой ошибки и каждого сообщения игры есть **ключ** словаря и **параметры**,
а слова сервер собирает на языке соединения.

- Язык — `?lang=ru|en` в адресе (`ws://…/ws?lang=en`) или `Lobby.setLang {lang}` в любой момент; какой получен —
  `info.lang` в HELLO и ответ `setLang`. Языки сервера — `info.langs`.
- Ошибка: `{code, key, args, message}`. Уведомление (`Pilot.notice`) и причина отключения (`Lobby.kicked`):
  `{key, args, text}`.
- Словари — `lang/ru.json` и `lang/en.json` в этом репозитории (копии словарей игры; ключи и параметры в обоих
  одинаковые). Шаблон — строка с подстановками: `{name}`; `{name:km}` — метры как «12,5 км» / «12.5 km»;
  `{name:m3}`; `{name:roman}` — уровень навыка I…V; `{name:q}` — в кавычках; `{n:plural:слиток|слитка|слитков}`.
- В `args` бывают вложенные сообщения `{key, args}` и их списки: например, у `module.need_skills` в `args.need` —
  список `skill.level` с `{skill, level}`.
- Названия из данных игры (навыки, корабли, руда, кланы, станции) приходят как есть — пока по-русски.

```
C→S [4,5,7,6,{"target":"a9"}]                                          Ship.lock, цель за 30 км
S→C [5,5,0,{"code":"out_of_range","key":"lock.range","args":{"range":24000},
            "message":"The target is beyond the lock range (24 km)"}]       ?lang=en
S→C [3,10,2,{"key":"notice.module_stopped","args":{"module":"Бур-1","why":{"key":"stop.hold_full","args":{}}},
            "text":"Бур-1: рудный трюм полон"}]                         ?lang=ru
```

Ветвитесь по `code` (вид) или `key` (точная причина), показывайте `message` / `text`. Клиенты репозитория отдают их
так: `RayError.code / .key / .args / .message`, `client.notices[i].key / .args / .text`; язык — опция `lang` или
переменная `RAY_LANG`.
