# ray_mcp — боты и ИИ-агенты для игры «Луч»

> **English summary.** A starter kit for writing bots and AI agents for «Луч» (project Ray), a browser space game
> in the spirit of EVE Online. It contains a zero-dependency protocol client in **TypeScript** (Node ≥ 22.12, run
> directly with `--experimental-strip-types`) and in **Python** (3.11+, stdlib only, including its own asyncio
> WebSocket client), a mining bot in both languages (in TypeScript also as a library class, to run on many pilots),
> a watcher, an **MCP server** that exposes a pilot's ship as tools to Claude Code / Claude Desktop, and an **LLM
> agent loop** over the Anthropic Messages API (official `anthropic` SDK — the only dependency, and only for that
> example). The server sends each ship once and then only its course changes; both clients fly every ship themselves
> with the game's own deterministic flight code and get the server's numbers bit for bit (`ts/flight`, a copy of
> the game's files, and `python/ray_mcp/flight.py`, its Python port).
> The wire protocol is documented in [PROTOCOL.md](PROTOCOL.md). Docs and logs are in Russian; code identifiers
> are in English. Set `RAY_URL` (default `ws://localhost:8773/ws`) and `RAY_KEY` (an API key from the game's
> *Профиль → Ключи API*); `RAY_LANG=en` makes the server's errors and notices English (every one also carries a
> dictionary key — see `lang/en.json`). MIT license.

Шаблон для тех, кто хочет, чтобы в «Луче» летал не только он сам: клиент протокола игры на TypeScript и Python без
единой зависимости, готовый бот-шахтёр на обоих языках, наблюдатель, MCP-сервер, через который корабль пилота
становится набором инструментов для Claude, и ИИ-агент на Anthropic Messages API.

## Что внутри

| Часть | TypeScript | Python |
|---|---|---|
| Клиент протокола | `ts/src/client.ts` | `python/ray_mcp/client.py` |
| Полёт кораблей (до бита как у игры) | `ts/flight/*.js` — копии файлов игры | `python/ray_mcp/flight.py` |
| Клиент WebSocket | встроенный в Node | `python/ray_mcp/ws.py` (RFC 6455 на asyncio) |
| Шахтёр — библиотека | `ts/src/miner.ts` (класс `Miner`) | — |
| Бот-шахтёр | `ts/examples/miner.ts` | `python/examples/miner.py` |
| Наблюдатель | `ts/examples/watch.ts` | — |
| Инструменты для ИИ | `ts/src/tools.ts` | `python/ray_mcp/tools.py` |
| MCP-сервер (stdio) | `ts/mcp/server.ts` | — |
| ИИ-агент (Messages API) | — | `python/examples/llm_agent.py` |

Описание протокола — [PROTOCOL.md](PROTOCOL.md): пакеты, вход, все классы с методами и событиями, обзор космоса и
полёт, коды ошибок, пределы, настоящий обмен с сервером, язык сообщений. Словари ошибок и сообщений — `lang/ru.json`,
`lang/en.json` (копии словарей игры).

**Этот репозиторий — подмодуль.** Он живёт внутри игры (`ray/ray_mcp`) и внутри ботов, которые на нём построены: свой
проект бота подключает его так же —

```bash
git submodule add https://github.com/NstdHome/ray_mcp.git ray_mcp
```

и берёт клиент, полёт и шахтёра отсюда: `import { RayClient } from './ray_mcp/ts/src/client.ts'`.

**Полёт клиент считает сам.** Сервер присылает корабль один раз, а дальше только повороты его курса; места и скорости
между ними клиент получает теми же подшагами, что сервер, до бита — корабль на орбите не стоит ни байта. Раз в 5 тиков
сервер присылает контрольную сумму; не сошлась — клиент сам просит обзор заново. У клиента `sums` и `lost` — сколько
сумм сошлось и сколько раз пришлось брать обзор заново (должно быть 0).

## Быстрый старт

Нужно: **Node.js 22.12+** (для TypeScript) и/или **Python 3.11+**. Ничего устанавливать не надо — ни `npm install`,
ни `pip install`.

1. **Ключ API.** В игре: **Профиль → Ключи API → Создать**. Имя ключа (например «шахтёр») игрок будет видеть рядом с
   каждым приказом бота. Ключ показывается один раз — сохраните его. В аккаунте до 5 ключей; удалённый ключ сразу
   отключает своих ботов.
2. **Переменные окружения.**

   ```bash
   export RAY_URL=ws://localhost:8773/ws     # адрес игры (wss://… для сервера за TLS); это значение по умолчанию
   export RAY_KEY=ray_ВАШ_КЛЮЧ
   export RAY_PILOT=Имя                     # необязательно: каким пилотом летать (без него — первый, что не ждёт подписки)
   export RAY_LANG=en                       # необязательно: язык ошибок и сообщений игры — ru (по умолчанию) или en
   ```

   В PowerShell: `$env:RAY_KEY = "ray_ВАШ_КЛЮЧ"`.
3. **Запуск шахтёра.**

   ```bash
   npm run miner                             # TypeScript (то же: node --experimental-strip-types --experimental-websocket ts/examples/miner.ts)
   python python/examples/miner.py           # Python
   ```

Ключ нигде не сохраняйте в файлах репозитория: только в окружении или в локальном конфиге, который не уходит в git.

## Шахтёр

Отстыковывается, варпает к ближайшему поясу астероидов, подлетает к ближайшему камню, захватывает его, включает все
буры; когда трюм почти полон — летит домой, причаливает и перекладывает руду в ангар. И снова. Каждый шаг — в лог:

```text
02:55:47 Отстыковываюсь от «Литейня Долы»
02:55:47 Варп к поясу «Дола — Пояс 1» (yarilo.b1), до него 415 383 км
02:56:11 Цель: астероид «Оливин» a9 — 10 983 ед. руды, 7,3 км
02:56:13 Цель захвачена
02:56:14 Буры работают: 2 шт. по «Оливин»
02:56:43 Трюм заполнен на 22 % — лечу домой, на «Литейня Долы»
02:57:03 Выгрузил руду в ангар: 880 ед. (Оливин × 880)
```

Ключи (одинаковые у TS и Python):

| Ключ | Что |
|---|---|
| `--pilot ИМЯ` | пилот по имени или id (иначе `RAY_PILOT`, иначе первый, что не ждёт подписки) |
| `--belt ID` | пояс (`yarilo.b2` или имя); без него — ближайший, где есть камни |
| `--full 0.95` | с какой заполненности трюма лететь домой |
| `--once` | один рейс и выход |
| `--max-seconds N` | выйти через N секунд |
| `--url URL` | адрес игры вместо `RAY_URL` |

В конце печатается строка `СВОДКА {…}` в JSON — её читают тесты; в ней и `sums`/`lost` — сверки полёта с сервером.
Связь пропала — шахтёр переподключается с нарастающей паузой (1 → 30 с); пилот ждёт его в игре 2 минуты, корабль за
это время никуда не девается.

В TypeScript тот же шахтёр — класс библиотеки: так один процесс ведёт сколько угодно пилотов аккаунта, каждого своим
соединением.

```ts
import { Miner } from './ts/src/miner.ts';
import { makeLog } from './ts/src/format.ts';

const m = new Miner({ key: process.env.RAY_KEY, pilot: 'Стриж-137', log: makeLog('[Стриж] ') });
const { code, summary } = await m.run();   // m.stop() — остановить
```

В аккаунте до 20 пилотов: три бесплатно, остальные с подпиской. Пилоты сверх трёх без подписки ждут (`locked` в
карточке): войти в них нельзя (`pilot_locked`).

## Наблюдатель

```bash
npm run watch -- --pilot Имя              # или node --experimental-strip-types --experimental-websocket ts/examples/watch.ts
```

Входит тем же ключом в того же пилота и печатает, что с ним происходит: приказы ботов («Бот «шахтёр» приказал:
Ship.warpTo(target="yarilo.b1")»), сообщения игры, выход и причаливание, захваты, модули, трюм, раз в 10 с —
положение. Сам ничего не приказывает. Ключи: `--every 10`, `--max-seconds N`.

## MCP-сервер: корабль как инструменты для Claude

`ts/mcp/server.ts` — сервер MCP по stdio (JSON-RPC 2.0: `initialize`, `ping`, `tools/list`, `tools/call`). С игрой
соединяется при первом вызове инструмента и переподключается сам. Инструменты:

| Инструмент | Что делает |
|---|---|
| `status` | где пилот, полёт, цели, модули, трюм, дом, новые сообщения игры |
| `look_around {kind?, limit?}` | ближайшие астероиды, корабли, станции, пояса, планеты с id и расстояниями |
| `undock` / `dock {station?}` | выйти в космос / причалить (без станции — домой) |
| `warp_to {target, distance?}` | варп к поясу, станции, планете |
| `approach {target}`, `orbit {target, range?}`, `stop` | полёт |
| `lock {target}` | захватить цель (ждёт конца захвата) |
| `activate_drills {target?}` / `deactivate_modules` | буры по захваченному астероиду / выключить всё |
| `cargo`, `unload` | трюм и ангар / руду из трюма в ангар (на станции) |
| `wait {seconds}` | подождать до 120 с; вернётся раньше, если трюм полон, причалили или вышли из варпа |

**Claude Code:**

```bash
claude mcp add ray -e RAY_URL=ws://localhost:8773/ws -e RAY_KEY=ray_ВАШ_КЛЮЧ -e RAY_PILOT=Имя \
  -- node --experimental-strip-types --experimental-websocket --disable-warning=ExperimentalWarning /путь/к/ray_mcp/ts/mcp/server.ts
```

Или файлом `.mcp.json` в проекте (ключ — из окружения, в файл его не пишите):

```json
{
  "mcpServers": {
    "ray": {
      "command": "node",
      "args": ["--experimental-strip-types", "--experimental-websocket", "--disable-warning=ExperimentalWarning",
               "/путь/к/ray_mcp/ts/mcp/server.ts"],
      "env": { "RAY_URL": "ws://localhost:8773/ws", "RAY_KEY": "${RAY_KEY}", "RAY_PILOT": "Имя" }
    }
  }
}
```

**Claude Desktop** — `claude_desktop_config.json` (Настройки → Разработчик → Изменить конфиг), тот же блок
`mcpServers`, только ключ вписывается значением (подстановки `${…}` там нет — не делитесь этим файлом). На Windows путь
пишется с прямыми слешами: `C:/work/ray/ray_mcp/ts/mcp/server.ts`.

Дальше можно просто попросить: «Выйди в космос, накопай руды и привези на станцию». Журнал сервера идёт в stderr
(`[ray-mcp] …`), в stdout — только протокол.

## ИИ-агент на Anthropic Messages API

`python/examples/llm_agent.py` — свой цикл вызова инструментов поверх Messages API через официальный SDK
`anthropic` (это единственная зависимость шаблона, и нужна она только этому примеру). Инструменты те же, что у
MCP-сервера. Модель получает цель, сама вызывает `status`, `warp_to`, `lock`… и пишет по фразе о каждом шаге.

```bash
pip install anthropic
ant auth login                             # или задайте ANTHROPIC_API_KEY
python python/examples/llm_agent.py --goal "добывай руду и вози на станцию" --max-steps 100
```

Доступ к API: проще всего войти через браузер командой `ant auth login` (аккаунт Claude Console, ключ создавать
не надо) — SDK сам находит этот вход. Или создайте ключ API в Claude Console и задайте `ANTHROPIC_API_KEY`.

| Переменная / ключ | Что |
|---|---|
| `ANTHROPIC_API_KEY` | ключ API, если вход не через `ant auth login` |
| `RAY_AI_MODEL` | модель, по умолчанию `claude-opus-5-5` |
| `RAY_AI_EFFORT` | глубина размышлений: `low`, `medium` (по умолчанию), `high`, `xhigh`, `max` |
| `ANTHROPIC_BASE_URL` | другой адрес API (тесты подставляют поддельный) |
| `--goal ТЕКСТ` | цель (по умолчанию «добывай руду и вози на станцию») |
| `--max-steps N` | сколько ответов модели самое большее (по умолчанию 200) — это и есть бюджет |
| `--max-seconds N` | выйти через N секунд |

Агент повторяет запрос при 429/5xx/529 (это делает SDK), кэширует начало разговора (`cache_control`), историю
только дописывает (ответ модели — как пришёл, с блоками размышлений), а когда она становится длинной — начинает
разговор заново с целью и текущим состоянием. Если модель отказалась отвечать, сервер API сам переспрашивает другую
модель (`fallbacks: "default"`; для моделей, которые это умеют). В конце — `СВОДКА` с числом
шагов и токенов. **Каждый шаг стоит денег** — начинайте с малого `--max-steps`.

## Свой бот

TypeScript:

```ts
import { RayClient } from './ts/src/client.ts';

const c = await RayClient.connect();          // RAY_URL или ws://localhost:8773/ws
await c.loginKey();                           // RAY_KEY
await c.enter();                              // RAY_PILOT или первый, что не ждёт подписки
c.on('notice', text => console.log('Игра:', text));
if (c.docked) await c.undock();
await c.until(() => c.me, { what: 'корабля в космосе' });
const belt = c.nearest('belt')[0];
await c.warpTo(belt.id);
```

Python:

```python
import asyncio, sys
sys.path.insert(0, 'python')
from ray_mcp import RayClient

async def main():
    c = await RayClient.connect()
    await c.login_key()
    await c.enter()
    c.on('notice', lambda text: print('Игра:', text))
    if c.docked:
        await c.undock()
    await c.until(lambda: c.me, what='корабля в космосе')
    belt = c.nearest('belt')[0]
    await c.warp_to(belt['id'])
    await c.close()

asyncio.run(main())
```

Клиент держит модель мира сам: `c.pilot`, `c.ship`, `c.cargo`, `c.modules`, `c.station`, `c.view` (что знает
корабль; места кораблей в нём клиент считает каждый тик), `c.celestials`, `c.asteroids()`, `c.ships()`, `c.me`;
`until(условие)` ждёт, пока условие станет истинным (проверяется после каждого пакета). Ошибки сервера — `RayError` с `code` из [PROTOCOL.md](PROTOCOL.md#10-коды-ошибок), точной
причиной `key` и `args` и текстом `message` на языке соединения; у сообщений игры в `c.notices` — `key`, `args`, `text`.
Ветвитесь по `code` или `key`, а не по тексту: его язык задаёт `RAY_LANG` (или опция `lang`). Все ключи с текстами —
`lang/ru.json` и `lang/en.json`, подробности — [PROTOCOL.md](PROTOCOL.md#13-язык-сообщений-ключи-и-словари).
Сервер **принимает приказ сразу, а исполняет на следующем тике**: ответ `true` значит «принято», подтверждение — в
событиях, а то, что сорвалось на тике, приходит сообщением игры (`notice`).

## Честная игра

- **Бюджет вызовов.** Сервер принимает не больше 30 вызовов в секунду на соединение; клиенты здесь сами держат 25.
  Не опрашивайте сервер в цикле — состояние приходит само (события и TICK раз в секунду), ждите через `until`.
- **Одно соединение на бота.** Пилотом могут управлять сразу до 4 соединений (браузер игрока и боты); пятое
  вытесняет самое старое. Не открывайте лишних и переподключайтесь с паузой, а не в цикле.
- **Игрок видит всё.** Каждый приказ бота приходит игроку событием `acted` с именем ключа, а в списке пилотов видно,
  какие боты подключены. Бот — помощник игрока, а не невидимка.
- **Ключ — как пароль.** Не публикуйте его, не кладите в репозиторий; утёк — удалите в профиле, боты на нём
  отключатся сразу.
- **ИИ стоит денег.** Ставьте `--max-steps` и следите за сводкой токенов.

## Проверки

```bash
npm test                    # всё по очереди (около 2 минут)
npm run test:ws             # клиент WebSocket на Python: локальный сервер, без сети и без игры
npm run test:flight         # полёт до бита: ts/flight — как в игре, Python — как ts/flight
npm run sync:flight         # взять ts/flight из игры заново (после правки полёта в игре)
npm run test:mcp            # MCP-сервер против игры в памяти
npm run test:agent          # ИИ-агент с поддельным Anthropic API (настоящий API не вызывается; нужен pip install anthropic)
npm run test:lang           # словари и язык сообщений (?lang=) у клиентов TypeScript и Python
npm run test:e2e            # оба шахтёра одновременно, по рейсу каждый
```

Проверкам с игрой нужна копия кода игры (её в этом репозитории нет): папка `eva/game` — путь задаёт `RAY_GAME`,
иначе ищется игра вокруг этого репозитория (он — подмодуль игры, `ray/ray_mcp`) или `../ray/eva/game` рядом с ним.
Без неё такие проверки пропускаются (полёт Python против `ts/flight` проверяется и без неё). Игра запускается
в памяти (`tools/mem-server.mjs` игры) на свободном порту, аккаунт и ключ создаются на лету.

## Устройство

```text
PROTOCOL.md               протокол и объектная модель
lang/ru.json, lang/en.json  ключи ошибок и сообщений игры с текстами (копии; в игре: node tools/lang-json.mjs <сюда>/lang)
package.json              скрипты npm (зависимостей нет)
tsconfig.json             для редактора (проверка типов: tsc --noEmit, если он у вас есть)
pyproject.toml            пакет ray_mcp (зависимостей нет)
tools/sync-flight.mjs     ts/flight из игры; --check — те же ли файлы
ts/
  flight/detmath.js       e^x как в fdlibm — копия файла игры
  flight/motion.js        шаг полёта, варп, motionHash — копия файла игры
  flight/mirror.js        что пилот знает о космосе и его полёт — копия файла игры
  src/protocol.ts         номера пакетов, коды ошибок, формы состояний
  src/client.ts           RayClient: соединение, объекты, вызовы, обзор и полёт, ожидание условий
  src/miner.ts            Miner — шахтёр как класс библиотеки
  src/format.ts           журнал, расстояния и объёмы по-русски, разбор ключей командной строки
  src/tools.ts            инструменты для ИИ (общие с MCP)
  examples/miner.ts       бот-шахтёр из командной строки
  examples/watch.ts       наблюдатель
  mcp/server.ts           MCP-сервер по stdio
  types/node-lite.d.ts    минимум типов Node для редактора
python/
  ray_mcp/ws.py          клиент WebSocket (RFC 6455, asyncio, ws:// и wss://)
  ray_mcp/client.py      RayClient — тот же API в snake_case
  ray_mcp/flight.py      полёт до бита — перевод ts/flight на Python
  ray_mcp/tools.py       инструменты для ИИ (те же, что у MCP)
  ray_mcp/fmt.py         журнал и числа по-русски
  examples/miner.py       бот-шахтёр
  examples/llm_agent.py   ИИ-агент на Messages API
tests/
  run.mjs                 все проверки
  test_ws.py              клиент WebSocket
  flight.test.mjs         полёт до бита: игра, TypeScript, Python (flight_check.py — сторона Python)
  mcp.test.mjs            MCP-сервер
  agent.test.mjs          ИИ-агент с поддельным API
  lang.test.mjs           словари и язык сообщений
  e2e.mjs                 сквозная: оба шахтёра
  lib.mjs                 игра в памяти, маленький клиент протокола, запуск процессов
```

## Лицензия

MIT — см. [LICENSE](LICENSE).
