"""RayClient — клиент протокола игры «Луч» для ботов на Python (asyncio, только стандартная библиотека).

    c = await RayClient.connect()           # адрес — из RAY_URL, иначе ws://localhost:8773/ws
    await c.login_key()                     # ключ — из RAY_KEY (делается в игре: Профиль → Ключи API)
    await c.enter('Стриж-137')              # пилот по имени или id; без аргумента — RAY_PILOT или первый
    await c.undock()
    await c.until(lambda: c.me)             # свой корабль появился в обзоре

Внутри: схема из HELLO, объекты сервера (Account, Pilot, Ship, Module, Inventory, Station) по id, живой обзор `view`
(что видит корабль), пинг раз в 10 с, не больше 25 вызовов в секунду, ошибки — RayError(code, message).
То же самое API, что у TypeScript-клиента (ts/src/client.ts), только имена — в стиле Python.

Полёт клиент считает сам, как браузер игрока (flight.py): сервер присылает корабль один раз, дальше — только повороты
курса, а места и скорости между ними клиент получает теми же подшагами, что сервер, до бита. Время от времени сервер
присылает контрольную сумму; не сошлась — клиент сам просит обзор заново (Ship.resync). sums и lost — сколько сумм
сошлось и сколько раз полёт пришлось брать заново (должно быть 0).
"""
from __future__ import annotations

import asyncio
import json
import math
import os
import time
from collections import deque
from typing import Any, Callable

from .ws import WebSocket, WebSocketError, ConnectionClosed
from .flight import Mirror, set_rules

DEFAULT_URL = 'ws://localhost:8773/ws'


class Pkt:
    HELLO, ADD, REMOVE, EVENT, CALL, RESULT, TICK, PING, PONG = range(9)


class Nav:
    STOP, ALIGN, APPROACH, ORBIT, KEEP, WARP, GOTO = range(7)


NAV_NAMES = ['Стоп', 'Разгон', 'Сближение', 'Орбита', 'Дистанция', 'Варп', 'Курс']


class Err:
    """Вид ошибки (code): по нему ветвится код бота. Точная причина — key и args ошибки (словари lang/*.json)."""
    BAD_REQUEST = 'bad_request'
    NO_OBJECT = 'no_object'
    NO_METHOD = 'no_method'
    TOO_FAST = 'too_fast'
    INTERNAL = 'internal'
    BAD_TOKEN = 'bad_token'
    LOGGED_IN = 'logged_in'
    REGISTER_LIMIT = 'register_limit'
    GOOGLE_OFF = 'google_off'
    GOOGLE_FAILED = 'google_failed'
    GOOGLE_UNKNOWN = 'google_unknown'
    GOOGLE_TAKEN = 'google_taken'
    GOOGLE_OTHER = 'google_other'
    BAD_KEY = 'bad_key'
    KEY_DENIED = 'key_denied'
    NO_KEY = 'no_key'
    KEYS_FULL = 'keys_full'
    NO_PILOT = 'no_pilot'
    PILOTS_FULL = 'pilots_full'
    PILOT_LOCKED = 'pilot_locked'   # пилот сверх бесплатных, а подписки нет: он ждёт, им не летает никто
    BAD_NAME = 'bad_name'
    NAME_TAKEN = 'name_taken'
    BAD_RACE = 'bad_race'
    RACE_LOCKED = 'race_locked'
    RACE_CHOSEN = 'race_chosen'
    BAD_FACE = 'bad_face'
    DOCKED = 'docked'
    IN_SPACE = 'in_space'
    NO_TARGET = 'no_target'
    OUT_OF_RANGE = 'out_of_range'
    TOO_CLOSE = 'too_close'
    IN_WARP = 'in_warp'
    NOT_LOCKED = 'not_locked'
    TOO_MANY_TARGETS = 'too_many_targets'
    BUSY = 'busy'
    CARGO_FULL = 'cargo_full'
    NO_ITEM = 'no_item'
    NO_SHIP = 'no_ship'
    CANT_FIT = 'cant_fit'
    NOT_YET = 'not_yet'
    PASSIVE = 'passive'
    NO_CHEATS = 'no_cheats'
    NO_BOOK = 'no_book'
    NO_SKILL = 'no_skill'
    BAD_SKILL = 'bad_skill'
    BAD_ATTRS = 'bad_attrs'
    RESPEC_WAIT = 'respec_wait'
    NO_CLAN = 'no_clan'
    NOT_HERE = 'not_here'
    MISSION = 'mission'
    NO_MISSION = 'no_mission'
    NOT_DONE = 'not_done'
    NOT_SOLD = 'not_sold'
    NO_JETONS = 'no_jetons'
    # ошибки самого клиента
    DISCONNECTED = 'disconnected'
    TIMEOUT = 'timeout'


PING_S = 10.0     # PING раз в 10 с
DEAD_S = 25.0     # без ответа 25 с — соединение мёртвое


def env(name: str) -> str | None:
    v = os.environ.get(name)
    return v if v else None


class RayError(Exception):
    """Ошибка вызова: code — вид (см. Err), key и args — точная причина (ключ словаря lang/*.json и параметры),
    message — для человека, на языке соединения."""

    def __init__(self, code: str, message: str | None = None, data: Any = None,
                 key: str | None = None, args: dict | None = None):
        super().__init__(message or code)
        self.code = code
        self.message = message or code
        self.data = data
        self.key = key
        self.args = args or {}


def with_lang(url: str, lang: str | None) -> str:
    """Адрес с языком сообщений: ?lang=ru|en (язык, уже заданный в адресе, остаётся)."""
    if not lang or '?lang=' in url or '&lang=' in url:
        return url
    return url + ('&' if '?' in url else '?') + 'lang=' + lang


def dist(a, b) -> float:
    return math.dist(a, b)


def surface(a: dict, b: dict) -> float:
    """Расстояние между поверхностями — то, что показывает обзор и по чему считаются дальности."""
    return max(0.0, math.dist(a['pos'], b['pos']) - (a.get('radius') or 0) - (b.get('radius') or 0))


class RemoteObject:
    """Объект сервера, как его видит клиент: id, имя класса, состояние (state) и события."""

    def __init__(self, client: 'RayClient', id: int, class_id: int, cls: str, state: Any):
        self.client = client
        self.id = id
        self.class_id = class_id
        self.cls = cls
        self.state = state
        self.removed = False
        self._handlers: dict[str, list[Callable]] = {}

    async def call(self, method: str, args: dict | None = None):
        return await self.client.call(self, method, args)

    def on(self, event: str, fn: Callable[[Any, 'RemoteObject'], None]) -> Callable[[], None]:
        """Подписаться на событие объекта ('changed', 'notice', 'acted', 'kicked'…). Возвращает функцию отписки."""
        self._handlers.setdefault(event, []).append(fn)
        return lambda: self._handlers.get(event, []).remove(fn) if fn in self._handlers.get(event, []) else None

    def fire(self, event: str, data: Any) -> None:
        for fn in list(self._handlers.get(event, [])):
            try:
                fn(data, self)
            except Exception as e:  # обработчик пользователя не должен ронять клиент
                self.client.log(f'ошибка в обработчике {self.cls}.{event}: {e!r}')

    def __repr__(self):
        return f'<{self.cls}#{self.id}>'


class RayClient:
    def __init__(self, url: str | None = None, *, log: Callable[[str], None] | None = None,
                 calls_per_second: int = 25, call_timeout: float = 20.0, connect_timeout: float = 10.0,
                 lang: str | None = None):
        # lang — язык сообщений сервера: 'ru' или 'en' (по умолчанию RAY_LANG, иначе русский)
        self.url = with_lang(url or env('RAY_URL') or DEFAULT_URL, lang or env('RAY_LANG'))
        self.log = log or (lambda msg: None)
        self.calls_per_second = calls_per_second
        self.call_timeout = call_timeout
        self.connect_timeout = connect_timeout
        self.ws: WebSocket | None = None
        self.schema: list[dict] = []
        self.info: dict | None = None
        self.objects: dict[int, RemoteObject] = {}
        # что знает корабль в космосе: id → сущность (корабли и астероиды); far — дальше сетки от своего корабля:
        # их места клиент считает (вокруг них летают видимые), но в ships(), asteroids() и nearest() их нет
        self.mirror = Mirror()
        self.view: dict[str, dict] = self.mirror.entities
        self.sums = 0                          # контрольных сумм сервера, что сошлись с полётом клиента
        self.lost = 0                          # сколько раз полёт разошёлся с сервером и обзор брался заново
        self._resync_at = 0.0
        self.tick = 0
        self.time = 0.0                        # время мира, с
        self.notices: list[dict] = []          # последние сообщения игры пилоту
        self.notice_seq = 0
        self.closed = False
        self.close_code = 0
        self.close_reason = ''
        self.kicked: str | None = None
        self.kicked_msg: dict | None = None   # причина отключения: {key, args, text}
        self._next_call = 1
        self._pending: dict[int, asyncio.Future] = {}
        self._waiters: list[tuple[Callable[[], Any], asyncio.Future]] = []
        self._listeners: dict[str, list[Callable]] = {}
        self._sent: deque[float] = deque()
        self._types: dict[str, dict] | None = None
        self._tasks: list[asyncio.Task] = []
        self._ping_at = 0.0
        self._pong_at = 0.0
        self._done = None

    # ---------------- соединение ----------------
    @classmethod
    async def connect(cls, url: str | None = None, **opts) -> 'RayClient':
        """Соединиться и дождаться HELLO и лобби."""
        c = cls(url, **opts)
        await c.open()
        return c

    async def open(self) -> 'RayClient':
        loop = asyncio.get_running_loop()
        self._done = loop.create_future()
        try:
            self.ws = await WebSocket.connect(self.url, timeout=self.connect_timeout)
        except (WebSocketError, OSError, ValueError) as e:
            raise RayError(Err.DISCONNECTED, f'Нет связи с сервером: {self.url} ({e})') from e
        self._tasks.append(loop.create_task(self._read_loop()))
        try:
            await self.until(lambda: self.info and self.find('Lobby'), timeout=self.connect_timeout, what='HELLO и лобби')
        except RayError:
            await self.close()
            raise
        self._pong_at = time.monotonic()
        self._tasks.append(loop.create_task(self._ping_loop()))
        return self

    async def _read_loop(self) -> None:
        try:
            async for text in self.ws:
                try:
                    p = json.loads(text)
                except ValueError:
                    continue
                if isinstance(p, list) and p:
                    self.receive(p)
        finally:
            self._on_closed(self.ws.close_code or 1006, self.ws.close_reason)

    async def _ping_loop(self) -> None:
        while not self.closed:
            await asyncio.sleep(PING_S)
            if self.closed:
                return
            now = time.monotonic()
            if self._ping_at > self._pong_at and now - self._ping_at > DEAD_S:
                self.log('сервер не отвечает на пинг — закрываю соединение')
                await self.ws.close(4000, 'no pong', timeout=1.0)
                return
            self._ping_at = now
            self.send([Pkt.PING, int(time.time() * 1000)])

    def _on_closed(self, code: int, reason: str) -> None:
        if self.closed:
            return
        self.closed = True
        self.close_code = code
        self.close_reason = reason or self.kicked or ''
        msg = f'Сервер отключил бота: {self.kicked}' if self.kicked else 'Связь с сервером потеряна'
        for f in self._pending.values():
            if not f.done():
                f.set_exception(RayError(Err.DISCONNECTED, msg))
        self._pending.clear()
        for _, f in self._waiters:
            if not f.done():
                f.set_exception(RayError(Err.DISCONNECTED, msg))
        self._waiters.clear()
        self.emit('close', code, self.close_reason)
        if self._done and not self._done.done():
            self._done.set_result((code, self.close_reason))

    async def close(self) -> None:
        """Закрыть соединение. Пилот остаётся в игре ещё ~2 минуты: новое соединение подхватит корабль как есть."""
        if self.ws and not self.ws.closed:
            await self.ws.close(1000, 'bye')
        for t in self._tasks:
            if not t.done() and t is not asyncio.current_task():
                t.cancel()
        self._on_closed(1000, 'bye')

    async def wait_closed(self) -> tuple[int, str]:
        return await self._done

    # ---------------- входящие пакеты ----------------
    def receive(self, p: list) -> None:
        kind = p[0]
        if kind == Pkt.HELLO:
            self.schema, self.info = p[1], p[2]
            self.time = (self.info or {}).get('time', 0)
            self._types = None
            # правила полёта (сетка, дальность сближения…) — из данных игры, как у сервера
            rules = next((s for s in ((self.info or {}).get('content') or {}).get('setting', []) if s.get('id') == 'rules'), None)
            if rules:
                set_rules(rules)
        elif kind == Pkt.ADD:
            oid, class_id, state = p[1], p[2], p[3]
            cls = self.schema[class_id]['name'] if class_id < len(self.schema) else f'Class{class_id}'
            obj = self.objects.get(oid)
            if obj:
                obj.state, obj.removed = state, False
            else:
                obj = self.objects[oid] = RemoteObject(self, oid, class_id, cls, state)
            if cls == 'Pilot':
                self._watch_pilot(obj)
            elif cls == 'Lobby':
                obj.on('kicked', self._on_kicked)
            self.emit('add', obj)
        elif kind == Pkt.REMOVE:
            obj = self.objects.pop(p[1], None)
            if obj:
                obj.removed = True
                self.emit('remove', obj)
        elif kind == Pkt.EVENT:
            obj = self.objects.get(p[1])
            if obj:
                events = self.schema[obj.class_id]['events']
                name = events[p[2]] if p[2] < len(events) else f'event{p[2]}'
                data = p[3]
                if name == 'changed' and isinstance(data, dict):
                    obj.state.update(data)
                    if obj.cls == 'Ship' and 'entity' in data and data['entity'] is None:
                        self.mirror.clear()   # на станции обзора нет (следующий начнётся с reset)
                obj.fire(name, data)
                self.emit('event', obj, name, data)
        elif kind == Pkt.RESULT:
            f = self._pending.pop(p[1], None)
            if f and not f.done():
                if p[2]:
                    f.set_result(p[3])
                else:
                    e = p[3] or {}
                    f.set_exception(RayError(e.get('code') or Err.INTERNAL, e.get('message'), e.get('data'), e.get('key'), e.get('args')))
        elif kind == Pkt.TICK:
            self.tick, self.time = p[1], p[2]
            v = p[3] or {}
            m = self.mirror
            sys = self.pilot.state.get('system') if self.pilot else None
            if sys and m.system is not sys:
                m.set_system(sys)
            m.self_id = self.ship.state.get('entity') if self.ship else None
            was = m.lost
            m.apply(p[1], p[2], v)
            if v.get('sum') is not None and not m.lost:
                self.sums += 1
            if m.lost:
                if not was:
                    self.lost += 1
                self.resync()
            self.emit('tick', v)
        elif kind == Pkt.PING:
            self.send([Pkt.PONG, p[1] if len(p) > 1 else None])
        elif kind == Pkt.PONG:
            self._pong_at = time.monotonic()
        self._check_waiters()

    def _on_kicked(self, data, obj) -> None:
        data = data or {}
        self.kicked = data.get('text') or data.get('key') or 'kicked'
        self.kicked_msg = data   # {key, args, text}
        self.emit('kicked', self.kicked)

    def _watch_pilot(self, p: RemoteObject) -> None:
        def notice(data, obj):
            self.notice_seq += 1
            d = data or {}   # {key, args, text}: key и args — для кода, text — на языке соединения
            self.notices.append({'at': time.time(), 'seq': self.notice_seq, 'key': str(d.get('key', '')),
                                 'args': d.get('args') or {}, 'text': str(d.get('text', ''))})
            del self.notices[:-50]
            self.emit('notice', self.notices[-1]['text'])
        p.on('notice', notice)
        p.on('acted', lambda data, obj: self.emit('acted', data))

    # ---------------- события клиента ----------------
    def on(self, event: str, fn: Callable) -> Callable[[], None]:
        """Подписка: 'add' (obj), 'remove' (obj), 'event' (obj, name, data), 'tick' (view), 'notice' (text),
        'acted' ({by, cls, method, args}), 'kicked' (text; key и args — в kicked_msg), 'close' (code, reason).
        У 'notice' — текст; key и args того же сообщения — в self.notices[-1]. Возвращает функцию отписки."""
        self._listeners.setdefault(event, []).append(fn)
        return lambda: self._listeners.get(event, []).remove(fn) if fn in self._listeners.get(event, []) else None

    def emit(self, event: str, *a) -> None:
        for fn in list(self._listeners.get(event, [])):
            try:
                fn(*a)
            except Exception as e:
                self.log(f'ошибка в обработчике {event}: {e!r}')

    # ---------------- вызовы ----------------
    def send(self, p: list) -> None:
        if self.ws and not self.ws.closed:
            asyncio.get_running_loop().create_task(self._send(json.dumps(p, ensure_ascii=False)))

    async def _send(self, text: str) -> None:
        try:
            await self.ws.send(text)
        except ConnectionClosed:
            pass

    def resolve(self, target) -> RemoteObject | None:
        """Объект по ссылке: сам объект, его id или имя класса (первый объект этого класса)."""
        if isinstance(target, RemoteObject):
            return target
        if isinstance(target, int):
            return self.objects.get(target)
        return self.find(target)

    async def call(self, target, method: str, args: dict | None = None):
        """Вызвать метод объекта: call(ship, 'approach', {'target': 'a12'}) или call('Ship', 'stop')."""
        obj = self.resolve(target)
        if not obj or obj.removed:
            raise RayError(Err.NO_OBJECT, f'Нет такого объекта: {target!r}')
        rpc = self.schema[obj.class_id]['rpc']
        if method not in rpc:
            raise RayError(Err.NO_METHOD, f'Нет команды {obj.cls}.{method}')
        await self._throttle()
        if self.closed or not self.ws or self.ws.closed:
            raise RayError(Err.DISCONNECTED, 'Нет связи с сервером')
        cid = self._next_call
        self._next_call += 1
        fut = asyncio.get_running_loop().create_future()
        self._pending[cid] = fut
        try:
            await self.ws.send(json.dumps([Pkt.CALL, cid, obj.id, rpc.index(method), args or {}], ensure_ascii=False))
        except ConnectionClosed as e:
            self._pending.pop(cid, None)
            raise RayError(Err.DISCONNECTED, 'Нет связи с сервером') from e
        try:
            return await asyncio.wait_for(fut, self.call_timeout)
        except asyncio.TimeoutError:
            self._pending.pop(cid, None)
            raise RayError(Err.TIMEOUT, f'Сервер не ответил на {obj.cls}.{method}') from None

    async def _throttle(self) -> None:
        """Не больше calls_per_second вызовов за любую секунду: лишние ждут своей очереди."""
        while True:
            now = time.monotonic()
            while self._sent and now - self._sent[0] >= 1.0:
                self._sent.popleft()
            if len(self._sent) < self.calls_per_second:
                self._sent.append(now)
                return
            await asyncio.sleep(1.0 - (now - self._sent[0]) + 0.005)

    # ---------------- ожидание ----------------
    async def until(self, pred: Callable[[], Any], timeout: float = 60.0, what: str = 'условия'):
        """Ждать, пока pred() не вернёт истинное значение (проверяется после каждого пакета сервера); вернуть его.
        Таймаут — RayError('timeout'); разрыв связи — RayError('disconnected')."""
        v = pred()
        if v:
            return v
        if self.closed:
            raise RayError(Err.DISCONNECTED, 'Нет связи с сервером')
        fut = asyncio.get_running_loop().create_future()
        entry = (pred, fut)
        self._waiters.append(entry)
        try:
            return await asyncio.wait_for(fut, timeout)
        except asyncio.TimeoutError:
            raise RayError(Err.TIMEOUT, f'Не дождались {what} за {round(timeout)} с') from None
        finally:
            if entry in self._waiters:
                self._waiters.remove(entry)

    def _check_waiters(self) -> None:
        for pred, fut in list(self._waiters):
            if fut.done():
                continue
            try:
                v = pred()
            except Exception as e:
                fut.set_exception(e)
                continue
            if v:
                fut.set_result(v)

    # ---------------- объекты ----------------
    def find(self, cls: str) -> RemoteObject | None:
        return next((o for o in self.objects.values() if o.cls == cls), None)

    def all(self, cls: str) -> list[RemoteObject]:
        return [o for o in self.objects.values() if o.cls == cls]

    @property
    def lobby(self):
        return self.find('Lobby')

    @property
    def account(self):
        return self.find('Account')

    @property
    def pilot(self):
        return self.find('Pilot')

    @property
    def ship(self):
        """Корабль, в котором сидит пилот (после пересадки или переоснащения объект Ship новый)."""
        p = self.pilot
        s = self.objects.get(p.state.get('ship')) if p else None
        if s:
            return s
        ships = self.all('Ship')
        return ships[-1] if ships else None

    @property
    def cargo(self):
        s = self.ship
        return self.objects.get(s.state.get('cargo')) if s else None

    @property
    def modules(self) -> list[RemoteObject]:
        s = self.ship
        return [self.objects[i] for i in (s.state.get('modules') or [])] if s else []

    @property
    def station(self):
        p = self.pilot
        sid = p.state.get('station') if p else None
        return self.objects.get(sid) if sid is not None else None

    @property
    def hangar(self):
        st = self.station
        return self.objects.get(st.state.get('hangar')) if st else None

    @property
    def docked(self) -> bool:
        p = self.pilot
        return bool(p and not p.state.get('inSpace') and self.station)

    @property
    def in_space(self) -> bool:
        p = self.pilot
        return bool(p and p.state.get('inSpace') and self.me)

    @property
    def me(self) -> dict | None:
        """Свой корабль в обзоре."""
        s = self.ship
        eid = s.state.get('entity') if s else None
        return self.view.get(eid) if eid else None

    @property
    def warping(self) -> bool:
        me = self.me
        return bool(me and (me.get('nav') or {}).get('mode') == Nav.WARP)

    @property
    def celestials(self) -> list[dict]:
        p = self.pilot
        return ((p.state.get('system') or {}).get('celestials') or []) if p else []

    def celestial(self, cid: str) -> dict | None:
        return next((c for c in self.celestials if c['id'] == cid), None)

    def asteroids(self) -> list[dict]:
        return [e for e in self.view.values() if e.get('kind') == 'asteroid' and not e.get('far')]

    def ships(self) -> list[dict]:
        me = self.me
        return [e for e in self.view.values() if e.get('kind') == 'ship' and not e.get('far') and (not me or e['id'] != me['id'])]

    def resync(self) -> None:
        """Полёт клиента разошёлся с сервером: весь обзор заново (Ship.resync). Сервер разрешает это раз в 2 с;
        клиент делает это сам, звать руками не нужно."""
        s = self.ship
        if not s or not s.state.get('entity') or self.closed or time.monotonic() - self._resync_at < 2.0:
            return
        self._resync_at = time.monotonic()

        async def go():
            try:
                await self.call(s, 'resync')
            except RayError:
                pass   # следующая попытка — на следующем тике
        self._tasks.append(asyncio.get_running_loop().create_task(go()))

    def type(self, tid: str) -> dict | None:
        """Тип предмета из данных игры (HELLO): объём, у бура — yield и range, у корпуса — cargo…"""
        if self._types is None:
            self._types = {t['id']: t for t in ((self.info or {}).get('content') or {}).get('type', [])}
        return self._types.get(tid)

    def type_name(self, tid: str) -> str:
        t = self.type(tid)
        return (t.get('short') or t.get('name')) if t else tid

    def thing(self, tid: str) -> dict | None:
        """Что-то в космосе по id: сущность обзора или небесное тело."""
        return self.view.get(tid) or self.celestial(tid)

    def distance_to(self, target) -> float:
        """Расстояние от своего корабля до поверхности цели, м (inf — нет корабля или цели)."""
        me = self.me
        t = self.thing(target) if isinstance(target, str) else target
        return surface(me, t) if me and t else math.inf

    def nearest(self, kind: str | None = None, limit: int = 10) -> list[dict]:
        """Ближайшие: сущности обзора и небесные тела по расстоянию — [{id, kind, name, distance, thing}]."""
        me = self.me
        if not me:
            return []
        out = []
        for t in [*(e for e in self.view.values() if not e.get('far')), *self.celestials]:
            if t['id'] == me['id'] or (kind and kind != 'all' and t.get('kind') != kind):
                continue
            out.append({'id': t['id'], 'kind': t.get('kind'), 'name': t.get('name'), 'distance': surface(me, t), 'thing': t})
        out.sort(key=lambda x: x['distance'])
        return out[:limit]

    def volume_of(self, inv) -> float:
        """Объём груза в инвентаре, м³."""
        if not inv:
            return 0.0
        return sum(((self.type(it['type']) or {}).get('volume') or 0) * it['qty'] for it in inv.state.get('items', []))

    def cargo_fill(self) -> float:
        """Заполненность трюма, 0…1."""
        cargo, s = self.cargo, self.ship
        cap = (cargo.state.get('capacity') if cargo else None) or (s.state.get('stats', {}).get('cargo') if s else 0) or 0
        return self.volume_of(cargo) / cap if cap else 0.0

    def drills(self) -> list[RemoteObject]:
        """Буры: модули, у типа которых есть yield."""
        return [m for m in self.modules if (self.type(m.state.get('type')) or {}).get('yield')]

    def locked_targets(self) -> list[str]:
        s = self.ship
        return [t['id'] for t in (s.state.get('targets') or []) if t.get('locked')] if s else []

    def is_locked(self, tid: str) -> bool:
        return tid in self.locked_targets()

    def home_station(self) -> dict | None:
        """Домашняя станция пилота: станция его расы, а без расы — стартовая."""
        content = (self.info or {}).get('content') or {}
        race = self.pilot.state.get('race') if self.pilot else None
        home = next((r.get('home') for r in content.get('race', []) if r['id'] == race), None) if race else None
        home = home or next((s.get('station') for s in content.get('setting', []) if s['id'] == 'start'), None)
        return self.celestial(home) if home else next((c for c in self.celestials if c['kind'] == 'station'), None)

    def rules(self) -> dict:
        """Правила полёта из данных игры: grid, warpMin, approach…"""
        content = (self.info or {}).get('content') or {}
        return next((s for s in content.get('setting', []) if s['id'] == 'rules'), {})

    # ---------------- вход ----------------
    async def login_key(self, key: str | None = None, pilot: str | None = None) -> dict:
        """Войти по ключу API (по умолчанию — из RAY_KEY). Дальше — enter(пилот)."""
        key = key or env('RAY_KEY')
        if not key:
            raise RayError(Err.BAD_REQUEST, 'Нет ключа API: задайте RAY_KEY (ключ делается в игре: Профиль → Ключи API)')
        await self.until(lambda: self.lobby, timeout=10, what='лобби')
        return await self.call(self.lobby, 'loginKey', {'key': key, **({'pilot': pilot} if pilot else {})})

    @property
    def pilots(self) -> list[dict]:
        """Пилоты аккаунта (до 20: три бесплатно, остальные с подпиской; у ждущих — locked)."""
        a = self.account
        return a.state.get('pilots', []) if a else []

    def pick_pilot(self, which: str | None = None) -> dict:
        """Найти пилота аккаунта по id или имени (без учёта регистра); без аргумента — первый, что не ждёт подписки."""
        pilots = self.pilots
        if not pilots:
            raise RayError(Err.NO_PILOT, 'В аккаунте нет пилотов — заведите пилота в игре')
        if not which:
            return next((x for x in pilots if not x.get('locked')), pilots[0])
        q = which.strip().lower()
        p = next((x for x in pilots if x['id'] == which), None) or next((x for x in pilots if x['name'].lower() == q), None)
        if not p:
            raise RayError(Err.NO_PILOT, f'Нет пилота «{which}»; в аккаунте: ' + ', '.join(x['name'] for x in pilots))
        return p

    async def enter(self, which: str | None = None) -> dict:
        """Войти пилотом (id или имя; без аргумента — RAY_PILOT, иначе первый) и дождаться его объектов."""
        p = self.pick_pilot(which or env('RAY_PILOT'))
        if not self.pilot or self.pilot.state.get('id') != p['id']:
            await self.call(self.account, 'enter', {'pilot': p['id']})
            await self.until(lambda: self.pilot and self.pilot.state.get('id') == p['id'] and self.ship, timeout=15, what='объектов пилота')
        return p

    async def leave(self):
        """Выйти из пилота обратно к выбору (соединение остаётся)."""
        return await self.call(self.account, 'leave')

    # ---------------- приказы: обёртки над методами сервера ----------------
    def _ship(self) -> RemoteObject:
        s = self.ship
        if not s:
            raise RayError(Err.NO_SHIP, 'Нет корабля: сначала войдите пилотом')
        return s

    def _station(self) -> RemoteObject:
        s = self.station
        if not s:
            raise RayError(Err.IN_SPACE, 'Корабль не на станции')
        return s

    async def undock(self):
        return await self.call(self._station(), 'undock')

    async def board(self, ship: str):
        return await self.call(self._station(), 'board', {'ship': ship})

    async def warp_to(self, target: str, distance: float = 0):
        return await self.call(self._ship(), 'warpTo', {'target': target, 'distance': distance})

    async def approach(self, target: str):
        return await self.call(self._ship(), 'approach', {'target': target})

    async def orbit(self, target: str, range: float = 5000):
        return await self.call(self._ship(), 'orbit', {'target': target, 'range': range})

    async def keep_at_range(self, target: str, range: float = 10000):
        return await self.call(self._ship(), 'keepAtRange', {'target': target, 'range': range})

    async def align_to(self, target: str):
        return await self.call(self._ship(), 'alignTo', {'target': target})

    async def move_to(self, point: list[float]):
        return await self.call(self._ship(), 'moveTo', {'point': list(point)})

    async def set_speed(self, fraction: float):
        return await self.call(self._ship(), 'setSpeed', {'fraction': fraction})

    async def stop(self):
        return await self.call(self._ship(), 'stop')

    async def dock(self, station: str):
        """Причалить: в дальности — сразу, близко — подлёт, далеко — варп и причаливание по прилёте."""
        return await self.call(self._ship(), 'dock', {'station': station})

    async def lock(self, target: str):
        return await self.call(self._ship(), 'lock', {'target': target})

    async def unlock(self, target: str):
        return await self.call(self._ship(), 'unlock', {'target': target})

    async def activate(self, module: RemoteObject, target: str | None = None):
        return await self.call(module, 'activate', {'target': target} if target else {})

    async def deactivate(self, module: RemoteObject):
        return await self.call(module, 'deactivate')

    async def move_items(self, src: RemoteObject, dst: RemoteObject, items: list[str] | None = None) -> dict:
        """Переложить стопки (все, если items не указаны) из одного инвентаря в другой — только на станции."""
        args = {'to': dst.id}
        if items is not None:
            args['items'] = items
        return await self.call(src, 'move', args)
