# ray_mcp — боты и ИИ-агенты для игры «Луч»

> **English summary.** Everything needed to write bots and AI agents for «Луч» (project Ray), a browser space game
> in the spirit of EVE Online. A Rust workspace: `ray-proto` is the wire protocol (binary WebSocket frames in
> postcard), its values, and the ships' flight computed bit for bit as the server computes it; `ray-client` is an
> async client for bots (tokio); `ray-mcp` is an MCP server (stdio, the official Rust SDK `rmcp`) that turns a
> pilot's ship into tools for any MCP client, such as Claude Code or Claude Desktop; `ray-miner` is an example mining
> bot, a program and a library; `ray-proto-wasm` is the protocol and the flight compiled to WebAssembly, the npm
> package `ray-proto` for bots in JavaScript. [PROTOCOL.md](PROTOCOL.md) describes the protocol in enough detail to
> write a client from scratch in any language. Set `RAY_URL` (default `ws://127.0.0.1:8771/ws`; on a site
> `wss://<site>/ws`) and `RAY_KEY` (an API key from the game's *Профиль → Ключи API*); `RAY_LANG=en` makes the game's
> own messages English. Docs and logs are in Russian, code identifiers in English. MIT license.

Всё, чтобы в «Луче» летал не только сам игрок: протокол игры и полёт кораблей на Rust, клиент для ботов, MCP-сервер,
через который корабль пилота становится набором инструментов для ИИ, пример бота-шахтёра и npm-пакет для ботов на
JavaScript.

## Что внутри

| Крейт | Что это |
|---|---|
| `ray-proto` | Протокол: пакеты и их двоичная кодировка (postcard), значения `Val`, версия, коды ошибок (`protocol.rs`, `val.rs`). Полёт кораблей до бита, как у сервера (`motion.rs`, `detmath.rs`), зеркало космоса пилота (`mirror.rs`), плавные кадры между тиками для рисования (`ballpark.rs`). Без ввода-вывода и без правил игры. |
| `ray-client` | Клиент для ботов на tokio: соединение, сетевые объекты с их состоянием, вызовы, события, сообщения игры, зеркало космоса. `mock.rs` — подставной сервер для тестов. |
| `ray-mcp` | MCP-сервер (stdio, на официальном Rust SDK `rmcp`): корабль пилота как 14 инструментов. |
| `ray-miner` | Пример бота — шахтёр: программа и библиотека. |
| `ray-proto-wasm` | `ray-proto` в WebAssembly для Node.js — npm-пакет `ray-proto`: пакеты, версия, зеркало космоса. |

Протокол описан в [PROTOCOL.md](PROTOCOL.md): соединение, кодировка кадров до байта, вход, все классы с методами и
событиями, обзор космоса и полёт, коды ошибок, пределы, настоящий обмен с сервером.

**Всё об игре боту присылает сервер.** Корабли, модули, руда, расы, системы и правила полёта приходят в первом пакете
(HELLO), сообщения игры — готовыми словами на языке соединения. В репозиторий ничего из игры не зашито: бот работает с
тем сервером, к которому подключился.

**Полёт клиент считает сам.** Сервер присылает корабль один раз, а дальше только повороты его курса; места и скорости
между ними клиент получает теми же подшагами, что сервер, до бита — корабль на орбите не стоит ни байта. Раз в 5 тиков
сервер присылает контрольную сумму; не сошлась — клиент сам просит обзор заново. Всё это уже сделано в `ray-proto`, и
им пользуются `ray-client` и npm-пакет.

## Сборка

Нужен Rust (stable, через [rustup](https://rustup.rs)).

```bash
git clone https://github.com/NstdHome/ray_mcp.git
cd ray_mcp
cargo build --release
```

Программы появятся в `target/release/`: `ray-mcp` и `ray-miner` (на Windows — `ray-mcp.exe` и `ray-miner.exe`).

## Ключ API и адрес игры

1. **Ключ.** В игре: **Профиль → Ключи API → Создать**. Имя ключа (например «шахтёр») игрок видит рядом с каждым
   приказом бота. Ключ показывается один раз — сохраните его. В аккаунте до 5 ключей; удалённый ключ сразу отключает
   своих ботов.
2. **Переменные окружения** — их читают `ray-mcp` и `ray-miner`:

| Переменная | Что | По умолчанию |
|---|---|---|
| `RAY_URL` | адрес игры: `wss://САЙТ_ИГРЫ/ws`, где `САЙТ_ИГРЫ` — сайт, на котором вы играете | `ws://127.0.0.1:8771/ws` |
| `RAY_KEY` | ключ API, `ray_…` | — (обязателен) |
| `RAY_PILOT` | каким пилотом летать: имя или id | первый пилот, который не ждёт подписки |
| `RAY_LANG` | язык сообщений игры: `ru` или `en` | `ru` |
| `RAY_BELT` | только шахтёр: пояс астероидов, ключ (`yarilo.b1`) или название | ближайший с астероидами |

Ключ — как пароль: по нему можно управлять всеми пилотами аккаунта. Не кладите его в репозиторий; `.mcp.json`,
`claude_desktop_config.json` и `.env` в этом репозитории уже в `.gitignore`.

## MCP-сервер: корабль пилота для ИИ

`ray-mcp` — MCP-сервер на stdio. Отдельного ИИ-агента в репозитории нет: его роль играет любой MCP-клиент (Claude
Code, Claude Desktop или другой) — он читает описания инструментов и сам ведёт корабль.

**Claude Code.** Соберите сервер и добавьте его:

```bash
cargo build --release -p ray-mcp
claude mcp add ray -e RAY_URL=wss://САЙТ_ИГРЫ/ws -e RAY_KEY=ray_ВАШ_КЛЮЧ -e RAY_PILOT=Имя -- /путь/к/ray_mcp/target/release/ray-mcp
```

На Windows путь — к `ray-mcp.exe`, например `C:/путь/к/ray_mcp/target/release/ray-mcp.exe`. `claude mcp list` покажет
сервер; с `--scope user` он будет доступен во всех проектах, а не только в текущем. Дальше — обычной просьбой:
«Посмотри status и накопай полный трюм руды».

**Claude Desktop.** Добавьте сервер в `claude_desktop_config.json` (Settings → Developer → Edit Config; на Windows
файл лежит в `%APPDATA%\Claude\`, на macOS — в `~/Library/Application Support/Claude/`) и перезапустите приложение:

```json
{
  "mcpServers": {
    "ray": {
      "command": "C:/путь/к/ray_mcp/target/release/ray-mcp.exe",
      "env": {
        "RAY_URL": "wss://САЙТ_ИГРЫ/ws",
        "RAY_KEY": "ray_ВАШ_КЛЮЧ",
        "RAY_PILOT": "Имя"
      }
    }
  }
}
```

`command` — абсолютный путь к собранному `ray-mcp`.

Как он работает:

- К игре подключается при первом вызове инструмента и заново — если связь пропала. Входит по ключу пилотом
  `RAY_PILOT`.
- Нет ключа — инструмент отвечает ошибкой с подсказкой, где его взять; сам сервер продолжает работать.
- Инструменты отвечают по-русски; `RAY_LANG=en` переводит на английский только слова самой игры (ошибки и сообщения).
- Свой журнал пишет в stderr с меткой `[ray-mcp]`; stdout занят протоколом MCP.
- Отказ игры (цель далеко, корабль в варпе…) приходит ответом инструмента с причиной — по нему агент решает, что делать
  дальше.

Инструменты:

| Инструмент | Что делает |
|---|---|
| `status` | где пилот и корабль, полёт и скорость, захваченные цели, модули, трюм, домашняя станция, новые сообщения игры |
| `look_around` | ближайшее с расстоянием до поверхности; `kind`: `all`, `asteroid`, `ship`, `station`, `belt`, `planet`, `star`; `limit` 1…50 (10) |
| `undock` | выйти со станции в космос |
| `dock` | причалить к `station` (по умолчанию — к домашней): в дальности — сразу, рядом — подлёт, далеко — варп |
| `warp_to` | варп к `target`; `distance` 0…100 000 м — выйти из варпа раньше |
| `approach` | подлететь к `target` |
| `orbit` | кружить вокруг `target` на `range` 0…200 000 м (5000) |
| `stop` | остановиться |
| `lock` | захватить `target` (астероид или корабль); ждёт конца захвата |
| `activate_drills` | включить все буры по захваченному астероиду `target` (по умолчанию — по первому захваченному) |
| `deactivate_modules` | выключить работающие модули (бур дорабатывает цикл) |
| `cargo` | что в трюме, а на станции — и в ангаре |
| `unload` | на станции: вся руда из трюма в ангар |
| `wait` | ждать `seconds` (1…120); вернётся раньше, если корабль причалил, вышел со станции, вышел из варпа, буры встали или трюм полон |

`target` и `station` — id из `look_around` или `status`: число (астероид, корабль) или ключ небесного тела
(`yarilo.st1`, `yarilo.b1`).

## Пример: шахтёр

```bash
export RAY_URL=wss://САЙТ_ИГРЫ/ws
export RAY_KEY=ray_ВАШ_КЛЮЧ
export RAY_PILOT=Имя                 # необязательно
cargo run --release -p ray-miner -- --once
```

В PowerShell переменные задаются так: `$env:RAY_KEY = "ray_ВАШ_КЛЮЧ"`.

Шахтёр выходит со станции, варпает к поясу, берёт ближайший астероид, который никто не бурит (бур другого корабля на
нём — его виден в `fx`; шахтёры одного флота делят занятые камни — `Claims`), держится от него на 0,7 дальности бура
(`keepAtRange`, не вплотную: тела сталкиваются), захватывает его и включает все буры; все камни в обзоре заняты —
летит к другому поясу. Когда трюм почти полон — летит на домашнюю станцию, перекладывает руду в ангар и начинает
заново. Каждый шаг пишет в журнал по-русски.

**Задания агентов.** На станции клана (кланы и их станции — `info.clans` в HELLO) шахтёр без задания берёт его у
старшего агента, которого открывает его рейтинг у клана (`Pilot.missionTake`; отказ — пробует уровень ниже). Дальше
копает только руду задания: сначала в поясе, который назвал агент, потом в любом поясе с этой рудой. Летит на станцию
клана, как только в трюме и в ангаре станции набралось столько, сколько просили (или трюм полон), выгружает руду и
сдаёт задание (`Pilot.missionDone`: клан платит своими деньгами, рейтинг растёт), потом берёт следующее. Руды задания
нет ни в одном поясе — бросает его (`Pilot.missionDrop`). На станции без агентов копает любую руду, как раньше.

**Пираты.** Налёт на корабль шахтёра — уведомление игры «Пираты варпают к вам» или «Засада пиратов» (ключи
`notice.raid`, `notice.raid_ambush`, `notice.raid_strong`, `notice.raid_lair`) или корабли в обзоре, чьё оружие или
глушитель работает по нему (`State::attackers`), — прерывает любой шаг: шахтёр выключает буры и сразу летит на
станцию, где выгружается (станцию задания, иначе домой). Пираты уходят от корабля, который ушёл в варп. На станции он
ждёт `--hide` секунд (минуту) и работает дальше. Держит глушителем (`State::held_by`) — варп невозможен: ждёт, пока
глушитель снимут (пират убит или ушёл), и уходит; корабль потерян — пилот просыпается дома, на станции, и шахтёр
продолжает оттуда. Пираты в обзоре — `State::pirates` (корпуса с `npc` в содержимом игры).

**Камни кончились.** В поясе нет камней (или нет руды задания, или все заняты шахтёрами флота) — шахтёр летит к
другому. Пустым пояс помечается для руды задания: кончился оливин — задание на сидерит снова идёт в этот пояс; «копать
нечего вообще» — для любой руды. Если так со всеми поясами, где ему можно копать (с `--belt` — с этим поясом; на задании — с поясами, где есть
его руда; иначе со всеми), он летит на станцию, где выгружается, и ждёт там `--rest` секунд (10 минут; выкопанный камень
отрастает целиком через время из правил игры `regrow`), потом смотрит пояса заново.

**Прокачка.** На станции бот растит пилота к кораблю своей работы — всё по тому, что говорит сервер (`info.clans`:
товары магазинов, цены и навыки, которых они просят; навыки, книги и очередь пилота; деньги кланов; ангар и корабли на
стоянке), правила игры в него не вшиты. Сначала навыки — они учатся долго: книга покупается у продавца и читается,
уровень ставится в очередь, и пока он учится, бот работает. Потом деньги: на всё, что осталось купить, у каждого клана
свои (деньги клана тратятся только в его магазине); не хватает — бот работает на этот клан. Потом тур: корпус
покупается у продавца и бот в него пересаживается (старый корабль остаётся на стоянке), модули покупаются и ставятся
у продавца каждого — между станциями вещи не возятся. Шахтёру нужен корабль с бурами: свой или стоящий здесь.

**Бой** (`--fight`). Боец — пилот боевого уровня: корабль, навыки и техника, на которых этот уровень посчитан, записаны
в настройке игры `combat` (`levels[].pilot`). Корпус — тот из флота уровня, чьи большие слоты бьют сильнее всего;
на него ставится ремонт (щит-ускоритель, иначе любой), лучшее орудие в каждый большой слот и ещё ремонты в оставшиеся
средние — пока хватает энергии и процессора корпуса. Пока бот не пилот 1-го уровня, он копает и растит пилота. Потом
берёт у агентов боевые задания того уровня, до пилота которого дорос (`Pilot.missionTake` с `kind`: `clear` —
«Зачистка», `guard` — «Охрана», по очереди), и растёт к пилоту следующего, когда рейтинг у клана открывает его
агентов. На месте задания: цель — кто держит корабль глушителем, иначе тот, по кому уже бьют его орудия, иначе
ближайший пират, что бьёт по нему, иначе ближайший пират, иначе склад; орбита — на 0,6 дальности самого короткого
орудия, не дальше `pirates.orbit`; захват, орудия на цель (чтобы перевести их, бот сначала их выключает: включение уже
работающего модуля сервер не меняет). На заставе, когда первая комната чиста, — к воротам и через них
(`Ship.gate`). Ремонты работают, пока корабль побит; прочность упала до `--retreat` — на станцию клана задания
(причал чинит), держат глушителем — бьёт по нему, пока не освободится. Задание выполнено — к агенту сдать
(`Pilot.missionDone`), и следующее.

| Ключ | Что |
|---|---|
| `--once` | один рейс и выход |
| `--full 0.5` | с какой доли трюма лететь домой: 0,05…1 (по умолчанию 0,95) |
| `--keep 0.7` | на какой доле дальности бура держаться от камня: 0,2…0,9 (по умолчанию 0,7) |
| `--max-seconds 600` | закончить через столько секунд |
| `--belt yarilo.b1` | пояс: ключ или название (или `RAY_BELT`); без него — ближайший с астероидами |
| `--no-missions` | без заданий агентов: любая руда, только домой |
| `--hide 60` | после налёта: сколько секунд ждать на станции, прежде чем лететь снова (по умолчанию 60) |
| `--rest 600` | камней нет ни в одном поясе, где можно копать: сколько секунд ждать на станции (по умолчанию 600) |
| `--fight` | работа — боевые задания агентов (пока нет корабля бойца — копает и растит пилота) |
| `--kinds clear,guard` | какие боевые задания просить по очереди: `clear` — «Зачистка», `guard` — «Охрана» |
| `--retreat 0.4` | при какой доле прочности бойцу лететь чиниться: 0,1…0,9 (по умолчанию 0,4) |
| `--no-grow` | не растить пилота: ни книг, ни навыков, ни кораблей, ни модулей |

- Связь пропала — подключается заново с растущей паузой (1 → 30 с); пилот ждёт его в игре 2 минуты.
- Код выхода: 0 — сделал, что просили; 1 — отказ, после которого пробовать снова бессмысленно (ключ не подошёл, ключу
  так нельзя, нет пилота, пилот ждёт подписки, неверный запрос); 2 — нет ключа.
- Последняя строка — `СВОДКА Summary { … }`: сколько раз вышел, варпал, захватил, накопал, причалил, выгрузил, рейсов,
  переподключений; `sums` — сколько контрольных сумм полёта сошлось, `lost` — сколько раз пришлось брать обзор заново
  (должно быть 0); `missions`, `handed`, `paid` — заданий взято, сдано и сколько за них заплатили кланы; `raids`,
  `fled`, `ships_lost` — налётов на корабль, ушёл от них, кораблей потеряно; `rests` — сколько раз ждал на станции,
  пока отрастут камни; `bought`, `read`, `learnt`, `boarded` — прокачка: куплено вещей, прочитано книг, уровней
  поставлено в очередь, пересадок; `fights`, `fights_done`, `kills`, `retreats`, `gates` — боевых заданий взято и
  сдано, пиратов сбито, уходов чиниться, ворот пройдено; `reason` — почему закончил.

Шахтёр — ещё и библиотека: в одной программе можно вести многих пилотов, каждого своим соединением.

```rust
use ray_miner::{Miner, MinerOptions};

let mut m = Miner::new(MinerOptions { url, key, pilot: Some("Стриж-137".into()), ..Default::default() });
let stop = m.stopper();              // stop.stop() из другой задачи — шахтёр заканчивает сразу
let switch = m.switch();             // switch.set(Work::Fight) — переключить работу на ходу
let (code, summary) = m.run().await;
```

`MinerOptions::pace` — сколько секунд игры идёт за секунду на часах (1 — настоящий сервер). Симуляция мира, которая
крутит игру быстрее, ставит свою скорость: все ожидания и паузы бота считаются во времени игры, а не по часам.

## npm-пакет для ботов на JavaScript

`ray-proto-wasm` — тот же `ray-proto`, собранный в WebAssembly: разбор и сборка пакетов и зеркало космоса, которое
летит до бита как сервер. Пакет собирается из исходников.

Один раз поставить цель сборки и `wasm-bindgen` (его версия должна совпадать с версией крейта `wasm-bindgen` —
0.2.130):

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
```

Собрать (из корня `ray_mcp`):

```bash
cargo build -p ray-proto-wasm --target wasm32-unknown-unknown --release
wasm-bindgen target/wasm32-unknown-unknown/release/ray_proto_wasm.wasm --target nodejs --out-dir ray-proto-wasm/pkg-node
```

Поставить в свой проект и подключить:

```bash
npm install /путь/к/ray_mcp/ray-proto-wasm
```

```js
const P = require('ray-proto');      // в ES-модуле: import P from 'ray-proto'
```

Папка `pkg-node` — результат сборки, в git её нет.

| Функция | Что |
|---|---|
| `constants()` | JSON-строка: `PROTOCOL_VERSION`, `CLOSE_VERSION`, номера пакетов `Pkt` (`HELLO` 0 … `PONG` 8) |
| `withVersion(url)` | адрес с версией протокола: `…/ws?v=4` |
| `decode(frame)` | кадр (`Uint8Array`) → JSON-строка пакета: `[0, schema, info]`, `[1, id, class, state]`, `[2, id]`, `[3, id, event, data]`, `[5, call, ok (0/1), value]`, `[6, tick, view]`, `[8, n]` |
| `encodeCall(call, obj, method, argsJson)` | кадр вызова; `args` — JSON-строка |
| `encodePing(n)`, `encodePong(n)` | кадры PING и PONG |
| `new Mirror(rulesJson)` | зеркало космоса; `rulesJson` — настройка `rules` из `info.content.setting` |
| `mirror.setCelestials(json)` | небесные тела системы: `Pilot.state.system.celestials` |
| `mirror.setMe(id)` | свой корабль: `Ship.state.entity` (`undefined` — нет) |
| `mirror.apply(frame)` | кадр TICK: применить и пролететь тик; `false` — сумма не сошлась, зовите `Ship.resync`; не TICK — исключение |
| `mirror.ships()`, `mirror.rocks()` | JSON-строки: корабли `{id, name, hull, pos, vel, radius, vmax, mode, target, far, fx}` и астероиды `{id, type, name, pos, radius, qty, belt, far}` |
| `mirror.tick`, `mirror.lost`, `mirror.clear()` | последний тик; потерял ли нить; забыть всё (при причаливании) |

Пример: войти по ключу, выйти со станции и смотреть, что вокруг (Node.js 22 и новее — там есть встроенный
`WebSocket`):

```js
const P = require('ray-proto');

const ws = new WebSocket(P.withVersion(process.env.RAY_URL ?? 'ws://127.0.0.1:8771/ws'));
ws.binaryType = 'arraybuffer';
const objs = new Map(), waits = new Map();
let schema, mirror, next = 1, lobby;
const find = cls => [...objs.values()].find(o => o.cls === cls);
const ship = () => objs.get(find('Pilot')?.state.ship);

// вызов по именам: номер класса и метода берётся из схемы
function call(obj, method, args = {}) {
  const id = next++;
  ws.send(P.encodeCall(id, obj.id, schema[obj.class].rpc.indexOf(method), JSON.stringify(args)));
  return new Promise((ok, fail) => waits.set(id, [ok, fail]));
}

ws.onmessage = e => {
  const frame = new Uint8Array(e.data);
  const p = JSON.parse(P.decode(frame));
  switch (p[0]) {
    case 0:                                                   // HELLO
      schema = p[1];
      mirror = new P.Mirror(JSON.stringify(p[2].content.setting.find(s => s.id === 'rules')));
      break;
    case 1: {                                                 // ADD
      const o = { id: p[1], class: p[2], cls: schema[p[2]].name, state: p[3] };
      objs.set(o.id, o);
      if (o.cls === 'Pilot') mirror.setCelestials(JSON.stringify(o.state.system.celestials));
      if (o.cls === 'Lobby') lobby(o);
      break;
    }
    case 2: objs.delete(p[1]); break;                         // REMOVE
    case 3: {                                                 // EVENT
      const o = objs.get(p[1]), ev = schema[o.class].events[p[2]];
      if (ev === 'changed') Object.assign(o.state, p[3]);
      if (ev === 'notice') console.log('игра:', p[3].text);
      if (o.cls === 'Ship' && ev === 'changed' && p[3].entity === null) mirror.clear();   // причалил
      break;
    }
    case 5: {                                                 // RESULT
      const [ok, fail] = waits.get(p[1]); waits.delete(p[1]);
      p[2] ? ok(p[3]) : fail(p[3]);
      break;
    }
    case 6:                                                   // TICK
      mirror.setMe(ship()?.state.entity ?? undefined);
      if (!mirror.apply(frame)) call(ship(), 'resync').catch(() => {});
      break;
  }
};

new Promise(ok => { lobby = ok; }).then(async l => {
  await call(l, 'loginKey', { key: process.env.RAY_KEY });
  const pilot = find('Account').state.pilots.find(p => !p.locked);
  await call(find('Account'), 'enter', { pilot: pilot.id });
  if (!find('Pilot').state.inSpace) await call(find('Station'), 'undock');
  setInterval(() => console.log(JSON.parse(mirror.rocks()).filter(r => !r.far).length, 'астероидов рядом'), 5000);
}).catch(err => console.error(err.message ?? err));
```

## ray-client в своём проекте на Rust

```toml
[dependencies]
ray-client = { git = "https://github.com/NstdHome/ray_mcp", rev = "<хеш коммита>" }
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }
```

`rev` закрепляет версию: протокол меняется вместе с сервером, и бот обновляется, когда вы этого хотите. Вместо `rev`
можно указать `tag = "…"` или `branch = "main"`. Без них Cargo возьмёт последний коммит ветки по умолчанию и запишет
его в `Cargo.lock`; `cargo update -p ray-client` подтянет новый. `ray-proto` отдельно подключать не нужно:
`ray-client` открывает его как `ray_client::ray_proto` (а также `ray_client::protocol`, `ray_client::val` и макрос
`ray_client::val!`).

```rust
use ray_client::{secs, val, CallError, Client};

#[tokio::main]
async fn main() -> Result<(), CallError> {
    let url = std::env::var("RAY_URL").unwrap_or_else(|_| "ws://127.0.0.1:8771/ws".into());
    let key = std::env::var("RAY_KEY").expect("нужен RAY_KEY");
    let c = Client::connect(&url).await?;              // версия протокола (?v=4) добавится сама
    c.login_key(&key, None).await?;
    c.enter(None).await?;                              // пилот по имени или id; None — первый, кто не ждёт подписки
    if c.state().docked() {
        c.call("Station", "undock", val!({})).await?;
        c.until(|s| s.in_space(), secs(15.0)).await?;
    }
    let s = c.state();
    for t in s.things().iter().take(10) {
        println!("{:>6} {:<9} {} — {:.0} м", t.id, t.kind, t.name, s.distance_to(t));
    }
    Ok(())
}
```

Что клиент делает сам:

- говорит серверу свою версию протокола; сервер другой версии — ошибка с кодом `version`;
- держит состояние сетевых объектов (`c.state()`), сливает `changed`, копит события и сообщения игры (`notices`);
- ведёт зеркало космоса и, если полёт разошёлся с сервером, сам просит обзор заново (`Ship.resync`); `sums` и `lost` в
  состоянии — сколько сумм сошлось и сколько раз пришлось брать обзор заново;
- сам себя ограничивает 25 вызовами в секунду (сервер отказывает после 30);
- раз в 10 с шлёт PING; нет ответа 25 с — закрывает соединение. Заново не подключается — это решает бот (как
  `ray-miner`).

Ошибка вызова — `CallError { code, key, message, value }`: `code` — вид отказа (коды — в
[PROTOCOL.md](PROTOCOL.md#12-коды-ошибок)), `message` — слова для человека.

## Тесты

```bash
cargo test
```

Игра для тестов не нужна: `ray-client/src/mock.rs` — подставной сервер с тем же протоколом (схема, вход по ключу,
пилоты, тики с контрольными суммами). Тесты проверяют:

- `ray-proto` — пакеты и значения туда и обратно, тихий тик в несколько байт, отказ другой версии, предел
  вложенности, математику fdlibm, кадры между тиками;
- `ray-client` — версию и вход по ключу, совпадение полёта с подставным сервером и повторный обзор после расхождения,
  слияние `changed`, сообщения игры и `kicked`, отказы (старая версия, обрыв, нет сервера);
- `ray-mcp` — собранный сервер по stdio: `initialize`, список инструментов, `status`, `look_around`, приказ, отказы,
  работу без ключа и с плохим ключом;
- `ray-miner` — остановку шахтёра извне;
- `ray-proto-wasm` — пакеты в JSON и обратно, полёт тика в зеркале и проверку его суммы.

## Правила для ботов

- Не больше 30 вызовов в секунду на соединение — лишние сервер отклоняет (`too_fast`).
- Пилотом управляют до 4 соединений сразу (браузеры игрока и боты); пятое вытесняет самое старое.
- Игрок видит каждый приказ бота: остальным соединениям пилота приходит событие `Pilot.acted` с именем ключа.
- Бот по ключу управляет пилотами аккаунта, но не делами аккаунта: создать или удалить пилота, ключи, Google — нельзя.

## Устройство репозитория

```
Cargo.toml              workspace: пять крейтов ниже
ray-proto/src/          protocol.rs (пакеты, версия, коды ошибок), val.rs (значения), motion.rs и detmath.rs (полёт),
                        mirror.rs (зеркало космоса), ballpark.rs (кадры между тиками)
ray-client/src/         lib.rs (клиент), mock.rs (подставной сервер для тестов)
ray-client/tests/       тесты клиента
ray-mcp/src/            main.rs (MCP-сервер на rmcp), tools.rs (инструменты), format.rs (числа по-русски)
ray-mcp/tests/          тесты MCP-сервера по stdio
ray-miner/src/          lib.rs (шахтёр), main.rs (программа)
ray-miner/tests/        тесты шахтёра
ray-proto-wasm/         src/lib.rs (функции для JavaScript), package.json (npm-пакет ray-proto)
PROTOCOL.md             описание протокола
```

## Лицензия

MIT — см. [LICENSE](LICENSE).
