"""Корабль как набор инструментов для ИИ — те же имена, аргументы и ответы, что у MCP-сервера (ts/src/tools.ts).

    tools = ShipTools(client)
    text = await tools.run('status', {})
    TOOLS — описания для API (name, description, input_schema).
"""
from __future__ import annotations

import math
import time

from .client import RayClient, RayError, Err, Nav, NAV_NAMES, surface
from .fmt import dist_text, vol_text, pct_text, num


def _obj(properties: dict | None = None, required: list[str] | None = None) -> dict:
    s = {'type': 'object', 'properties': properties or {}, 'additionalProperties': False}
    if required:
        s['required'] = required
    return s


_TARGET = {'type': 'string', 'description': 'id цели: из look_around или status (астероид «a12», станция «yarilo.st1», пояс «yarilo.b1»…)'}

# name, description, input_schema — в форме Anthropic Messages API (у MCP то же, но inputSchema)
TOOLS = [
    {'name': 'status', 'description': 'Состояние пилота и корабля: где он (на станции или в космосе, что рядом), полёт и скорость, захваченные цели, модули, трюм, домашняя станция и новые сообщения игры. Начинай с него.',
     'input_schema': _obj()},
    {'name': 'look_around', 'description': 'Ближайшие объекты с расстояниями до поверхности: астероиды (руда и запас), корабли, станции, пояса астероидов, планеты. Их id годятся для остальных инструментов.',
     'input_schema': _obj({'kind': {'type': 'string', 'enum': ['all', 'asteroid', 'ship', 'station', 'belt', 'planet', 'star'], 'description': 'что показать (по умолчанию all)'},
                           'limit': {'type': 'integer', 'minimum': 1, 'maximum': 50, 'description': 'сколько объектов (по умолчанию 10)'}})},
    {'name': 'undock', 'description': 'Отстыковаться от станции и выйти в космос.', 'input_schema': _obj()},
    {'name': 'dock', 'description': 'Причалить к станции: в дальности — сразу, рядом — подлёт, далеко — варп и причаливание по прилёте (потом wait). Без station — к домашней станции.',
     'input_schema': _obj({'station': {'type': 'string', 'description': 'id станции, например yarilo.st1 (по умолчанию — домашняя)'}})},
    {'name': 'warp_to', 'description': 'Варп к объекту: пояс астероидов, станция, планета, далёкий астероид. Ближе 150 км варп не работает — тогда approach. Варп начинается, когда корабль разгонится и повернёт (несколько секунд); дальше — wait.',
     'input_schema': _obj({'target': _TARGET, 'distance': {'type': 'number', 'minimum': 0, 'maximum': 100000, 'description': 'выйти из варпа на столько метров раньше (по умолчанию 0)'}}, ['target'])},
    {'name': 'approach', 'description': 'Лететь к объекту и остановиться у него (в 50 м от поверхности). Чтобы бур достал астероид, нужно быть ближе 12 км.',
     'input_schema': _obj({'target': _TARGET}, ['target'])},
    {'name': 'orbit', 'description': 'Кружить вокруг объекта на заданном расстоянии.',
     'input_schema': _obj({'target': _TARGET, 'range': {'type': 'number', 'minimum': 0, 'maximum': 200000, 'description': 'расстояние, м (по умолчанию 5000)'}}, ['target'])},
    {'name': 'stop', 'description': 'Остановить корабль.', 'input_schema': _obj()},
    {'name': 'lock', 'description': 'Захватить цель (астероид или корабль): без захвата буры не включаются. Ждёт конца захвата (около 2 с). Дальность захвата — в status.',
     'input_schema': _obj({'target': _TARGET}, ['target'])},
    {'name': 'activate_drills', 'description': 'Включить все буры по захваченному астероиду (бур достаёт на 12 км). Без target — по первой захваченной цели. Буры работают циклами и сами встают, когда трюм полон или камень кончился.',
     'input_schema': _obj({'target': {'type': 'string', 'description': 'id захваченного астероида (по умолчанию — первый захваченный)'}})},
    {'name': 'deactivate_modules', 'description': 'Выключить все работающие модули (бур доработает текущий цикл).', 'input_schema': _obj()},
    {'name': 'cargo', 'description': 'Что в трюме, а на станции — и в ангаре: предметы, количество, объём.', 'input_schema': _obj()},
    {'name': 'unload', 'description': 'Только на станции: переложить всю руду из трюма в ангар станции.', 'input_schema': _obj()},
    {'name': 'wait', 'description': 'Подождать до N секунд, пока корабль летит, варпит или копает. Вернётся раньше, если трюм заполнился, корабль причалил или вышел из варпа. Отвечает сообщениями игры и кратким состоянием.',
     'input_schema': _obj({'seconds': {'type': 'number', 'minimum': 1, 'maximum': 120, 'description': 'сколько ждать, с'}}, ['seconds'])},
]

# уведомления, после которых буры стоят: модуль остановлен игрой (трюм полон, астероид выработан, цель потеряна…)
STOPPED = {'notice.module_stopped', 'notice.target_lost'}
KIND_WORD = {'asteroid': 'астероид', 'ship': 'корабль', 'station': 'станция', 'belt': 'пояс', 'planet': 'планета', 'star': 'звезда'}


def _int(n: float) -> str:
    return num(round(n))


class ShipTools:
    """Исполнитель инструментов над соединением с игрой: помнит, какие сообщения игры уже показаны."""

    def __init__(self, client: RayClient):
        self.client = client
        self.seen = 0

    async def run(self, name: str, args: dict | None = None) -> str:
        c, a = self.client, args or {}
        if not c.pilot or not c.ship:
            raise RayError(Err.NO_PILOT, 'Бот не вошёл пилотом')
        if name == 'status':
            return self.status()
        if name == 'look_around':
            return self.look_around(a.get('kind') or 'all', a.get('limit') or 10)
        if name == 'undock':
            if not c.docked:
                return 'Корабль уже в космосе.\n' + self.brief()
            st = c.station.state['name']
            await c.undock()
            await c.until(lambda: c.in_space, timeout=15, what='выхода в космос')
            return f'Отстыковались от «{st}», корабль в космосе.\n' + self.brief()
        if name == 'dock':
            home = c.home_station()
            sid = str(a.get('station') or (home['id'] if home else ''))
            st = c.celestial(sid)
            if not st or st['kind'] != 'station':
                raise RayError(Err.NO_TARGET, f'Нет станции «{sid}»: станции — в look_around kind=station')
            if c.docked:
                return f"Уже на станции «{c.station.state['name']}»."
            d = c.distance_to(st)
            await c.dock(sid)
            if await self._soon(lambda: c.docked, 3):
                return f"Причалили: «{st['name']}»."
            how = 'разгон, варп и причаливание по прилёте' if d > self.warp_min() else 'подлёт и причаливание'
            return f"Курс на «{st['name']}» ({dist_text(d)}): {how}. Ждите (wait)."
        if name == 'warp_to':
            t = self.thing(a.get('target'))
            d = c.distance_to(t)
            await c.warp_to(t['id'], float(a.get('distance') or 0))
            return f"Разгон для варпа к «{t['name']}» ({dist_text(d)}). Варп начнётся, когда корабль наберёт скорость и повернёт; дальше — wait."
        if name == 'approach':
            t = self.thing(a.get('target'))
            await c.approach(t['id'])
            return f"Летим к «{t['name']}» ({t['id']}), до него {dist_text(c.distance_to(t))}."
        if name == 'orbit':
            t = self.thing(a.get('target'))
            r = float(a.get('range') or 5000)
            await c.orbit(t['id'], r)
            return f"Орбита вокруг «{t['name']}» на {dist_text(r)}; сейчас до него {dist_text(c.distance_to(t))}."
        if name == 'stop':
            await c.stop()
            return 'Стоп: корабль тормозит.'
        if name == 'lock':
            t = self.thing(a.get('target'))
            await c.lock(t['id'])
            lt = (c.ship.state.get('stats') or {}).get('lockTime') or 2
            if await self._soon(lambda: c.is_locked(t['id']), lt + 5):
                return f"Захвачено: «{t['name']}» ({t['id']})."
            return f"Захват «{t['name']}» ещё идёт или сорвался — посмотрите status."
        if name == 'activate_drills':
            return await self.activate_drills(a.get('target'))
        if name == 'deactivate_modules':
            on = [m for m in c.modules if m.state['active'] and not m.state['stopping']]
            for m in on:
                await c.deactivate(m)
            return f'Выключаю модулей: {len(on)} (бур доработает текущий цикл).' if on else 'Работающих модулей нет.'
        if name == 'cargo':
            return self.cargo_text(True)
        if name == 'unload':
            if not c.docked or not c.cargo or not c.hangar:
                raise RayError(Err.IN_SPACE, 'Выгружать можно только на станции — сначала dock')
            ore = [it for it in c.cargo.state['items'] if (c.type(it['type']) or {}).get('cat') == 'ore']
            if not ore:
                return 'Руды в трюме нет.'
            r = await c.move_items(c.cargo, c.hangar, [it['id'] for it in ore])
            return f"В ангар «{c.station.state['name']}» переложено {_int(r['moved'])} ед. руды.\n" + self.cargo_text(True)
        if name == 'wait':
            return await self.wait(float(a.get('seconds') or 10))
        raise RayError(Err.NO_METHOD, 'Нет такого инструмента: ' + str(name))

    async def _soon(self, pred, seconds: float) -> bool:
        try:
            await self.client.until(pred, timeout=seconds)
            return True
        except RayError as e:
            if e.code == Err.TIMEOUT:
                return False
            raise

    def warp_min(self) -> float:
        return self.client.rules().get('warpMin') or 150_000

    def thing(self, tid) -> dict:
        """Цель по id: сущность обзора или небесное тело; нет — понятная ошибка."""
        t = self.client.thing(tid) if isinstance(tid, str) else None
        if not t:
            raise RayError(Err.NO_TARGET, f'Нет цели «{tid}» — возьмите id из look_around')
        return t

    def origin(self) -> dict | None:
        """Откуда мерить: свой корабль, а на станции — сама станция."""
        c = self.client
        return c.me or (c.celestial(c.station.state['id']) if c.station else None)

    def describe(self, t: dict) -> str:
        k = t.get('kind')
        if k == 'asteroid':
            return f"астероид «{t['name']}», {_int(t.get('qty', 0))} ед."
        if k == 'ship':
            return f"корабль «{self.client.type_name(t.get('hull', ''))}» пилота {t.get('name')}"
        return f"{KIND_WORD.get(k, k)} «{t.get('name')}»"

    def look_around(self, kind: str = 'all', limit: int = 10) -> str:
        c, o = self.client, self.origin()
        if not o:
            return 'Корабль не в космосе и не на станции.'
        n = max(1, min(50, int(limit or 10)))
        me_id = c.me['id'] if c.me else None
        here = c.station.state['id'] if c.station else None
        items = [t for t in [*c.view.values(), *c.celestials]
                 if t['id'] not in (me_id, here) and (not kind or kind == 'all' or t.get('kind') == kind)]
        rows = sorted(((t, surface(o, t)) for t in items), key=lambda x: x[1])[:n]
        head = f"На станции «{c.station.state['name']}»; расстояния — от неё." if c.docked else f'Вокруг корабля (ближайшие {len(rows)}):'
        if not rows:
            return head + '\nНичего не видно' + (f' ({KIND_WORD.get(kind, kind)})' if kind and kind != 'all' else '') + '.'
        return head + '\n' + '\n'.join(f"{t['id']} · {self.describe(t)} · {dist_text(d)}" for t, d in rows)

    async def activate_drills(self, tid: str | None = None) -> str:
        c = self.client
        drills = c.drills()
        if not drills:
            raise RayError(Err.NO_ITEM, 'На корабле нет буров')
        tid = tid or next((x for x in c.locked_targets() if (c.view.get(x) or {}).get('kind') == 'asteroid'), None)
        if not tid:
            raise RayError(Err.NOT_LOCKED, 'Нет захваченного астероида: сначала lock')
        t = self.thing(tid)
        errors: list[str] = []
        asked = 0
        for m in drills:
            s = m.state
            if s['active'] and not s['stopping'] and s['target'] == tid:
                continue
            try:
                await c.activate(m, tid)
                asked += 1
            except RayError as e:
                errors.append(e.message)

        def on():
            return len([m for m in c.drills() if m.state['active'] and not m.state['stopping'] and m.state['target'] == tid])
        if asked:
            await self._soon(lambda: on() >= len(drills) - len(errors), 3)
        rng = min((c.type(m.state['type']) or {}).get('range') or 0 for m in drills)
        text = (f"Буры работают: {on()} из {len(drills)} по «{t['name']}» ({tid}), до него {dist_text(c.distance_to(t))}, "
                f'дальность бура {dist_text(rng)}.')
        if errors:
            text += '\nНе включились: ' + '; '.join(dict.fromkeys(errors))
        return text

    def cargo_text(self, with_hangar: bool) -> str:
        c = self.client

        def items(inv) -> str:
            lst = inv.state.get('items', []) if inv else []
            return ', '.join(f"{c.type_name(it['type'])} × {_int(it['qty'])} ({vol_text(((c.type(it['type']) or {}).get('volume') or 0) * it['qty'])})"
                             for it in lst) or 'пусто'
        cap = (c.cargo.state.get('capacity') if c.cargo else 0) or 0
        s = f'Трюм: {vol_text(c.volume_of(c.cargo))} из {vol_text(cap)} ({pct_text(c.cargo_fill())}): {items(c.cargo)}'
        if with_hangar and c.hangar:
            s += f"\nАнгар «{c.station.state['name']}»: {items(c.hangar)}"
        return s

    def new_notices(self) -> list[str]:
        c = self.client
        out = [n['text'] for n in c.notices if n['seq'] > self.seen][-8:]
        self.seen = c.notice_seq
        return out

    def where(self) -> str:
        c = self.client
        if c.docked:
            return f"на станции «{c.station.state['name']}» ({c.station.state['id']})"
        me = c.me
        if not me:
            return 'в космосе (корабль ещё не в обзоре)'
        nav = me.get('nav') or {}
        if nav.get('mode') == Nav.WARP:
            t = c.thing(nav['target']) if nav.get('target') else None
            return 'в варпе' + (f" → «{t['name']}»" if t else '')
        near = min(((x, surface(me, x)) for x in c.celestials if x['kind'] != 'star'), key=lambda p: p[1], default=None)
        text = 'в космосе'
        if near:
            text += f", ближе всего «{near[0]['name']}» ({near[0]['id']}) — {dist_text(near[1])}"
        return text + f'; астероидов в обзоре: {len(c.asteroids())}'

    def brief(self) -> str:
        c, me = self.client, self.client.me
        parts = ['Где: ' + self.where()]
        nav = (me or {}).get('nav') or {}
        if me and nav.get('mode') != Nav.WARP:
            v = math.hypot(*me['vel'])
            t = f" → {nav['target']}" if nav.get('target') else ''
            parts.append(f"Полёт: {NAV_NAMES[nav.get('mode') or 0]}{t}, {_int(v)} из {_int(me.get('vmax', 0))} м/с")
        parts.append(f'Трюм: {pct_text(c.cargo_fill())}')
        return '\n'.join(parts)

    def status(self) -> str:
        c = self.client
        p, ship = c.pilot.state, c.ship.state
        content = (c.info or {}).get('content') or {}
        race = next((r['name'] for r in content.get('race', []) if r['id'] == p.get('race')), p.get('race')) if p.get('race') else 'не выбрана'
        home = c.home_station()
        lines = [f"Пилот: {p['name']}, раса: {race}; дом — " + (f"«{home['name']}» ({home['id']})" if home else 'неизвестен')]
        lines += [l for l in self.brief().split('\n') if not l.startswith('Трюм')]
        stats = ship.get('stats') or {}
        lines.append(f"Корабль: «{ship['name']}» ({ship['hull']}); захват до {dist_text(stats.get('lockRange') or 0)}, целей до {stats.get('maxTargets')}")
        targets = [f"{t['id']} — {'захвачена' if t['locked'] else 'захватывается'}" + (f', {dist_text(c.distance_to(t["id"]))}' if t['id'] in c.view else '')
                   for t in ship.get('targets', [])]
        lines.append('Цели: ' + ('; '.join(targets) or 'нет'))
        mods = []
        for i, m in enumerate(c.modules):
            s = m.state
            what = ('выключается' if s['stopping'] else 'работает' + (f" по {s['target']}" if s['target'] else '')) if s['active'] else 'выключен'
            mods.append(f'#{i} {c.type_name(s["type"])} — {what}')
        lines.append('Модули: ' + ('; '.join(mods) or 'нет'))
        lines.append(self.cargo_text(False))
        news = self.new_notices()
        if news:
            lines.append('Сообщения игры: ' + ' | '.join(news))
        return '\n'.join(lines)

    async def wait(self, seconds: float) -> str:
        c = self.client
        s = max(1.0, min(120.0, seconds))
        t0, docked0, seq0, full0 = time.monotonic(), c.docked, c.notice_seq, c.cargo_fill() >= 0.999
        state = {'warped': c.warping}   # варп, начатый и до, и во время ожидания: вернуться, когда он кончится

        def why() -> str:
            if c.docked != docked0:
                return 'корабль причалил' if c.docked else 'корабль в космосе'
            if c.warping:
                state['warped'] = True
            elif state['warped'] and c.me:
                return 'варп окончен'
            if any(n['seq'] > seq0 and n['key'] in STOPPED for n in c.notices):
                return 'буры остановились'
            if not full0 and c.cargo_fill() >= 0.999:
                return 'трюм полон'
            return ''
        try:
            reason = await c.until(why, timeout=s)
        except RayError as e:
            if e.code != Err.TIMEOUT:
                raise
            reason = ''
        took = round(time.monotonic() - t0)
        return f"Прошло {took} с" + (f' — {reason}' if reason else '') + '.\n' + self.status()
