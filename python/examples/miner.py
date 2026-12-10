"""Бот-шахтёр (то же, что ts/examples/miner.ts): отстыковаться, варп к поясу, подлететь к ближайшему астероиду,
захватить, включить все буры; трюм почти полон — домой, на станцию, руду в ангар; и снова. Каждый шаг — в лог.

    RAY_URL=ws://localhost:8773/ws RAY_KEY=ray_… python python/examples/miner.py

Ключи: --pilot ИМЯ (или RAY_PILOT; без него — первый пилот аккаунта), --belt ID (пояс; без него — ближайший),
--full 0.95 (с какой заполненности трюма лететь домой), --once (один рейс и выход), --max-seconds N (выйти через N с).
В конце печатает строку «СВОДКА {json}» — её читают тесты.
"""
from __future__ import annotations

import argparse
import asyncio
import json
import math
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))   # ray_mcp без установки

from ray_mcp import RayClient, RayError, Err, env, DEFAULT_URL          # noqa: E402
from ray_mcp.fmt import setup_console, make_log, dist_text, vol_text, pct_text, num  # noqa: E402

FATAL = {Err.BAD_KEY, Err.KEY_DENIED, Err.NO_PILOT, Err.PILOT_LOCKED, Err.BAD_REQUEST}


class Stop(Exception):
    """Время вышло или Ctrl+C."""


class Miner:
    def __init__(self, opts):
        self.url = opts.url or env('RAY_URL') or DEFAULT_URL
        self.key = env('RAY_KEY')
        self.pilot = opts.pilot or env('RAY_PILOT')
        self.belt = opts.belt or env('RAY_BELT')
        self.once = opts.once
        self.full = min(1.0, max(0.05, opts.full))
        self.deadline = time.monotonic() + opts.max_seconds if opts.max_seconds else math.inf
        self.log = make_log()
        self.summary = {'pilot': '', 'undocked': 0, 'warps': 0, 'locked': 0, 'mined': 0, 'docked': 0, 'unloaded': 0,
                        'trips': 0, 'reconnects': 0, 'sums': 0, 'lost': 0, 'reason': ''}
        self.empty_belts: set[str] = set()
        self.home_id: str | None = None
        self.stopping = False

    # ---- время ----
    def left(self) -> float:
        return self.deadline - time.monotonic()

    def check(self) -> None:
        if self.stopping or self.left() <= 0:
            raise Stop()

    async def wait(self, c: RayClient, pred, timeout: float, what: str):
        """Ждать условия, но не дольше, чем осталось времени у бота."""
        self.check()
        try:
            return await c.until(pred, timeout=min(timeout, self.left()), what=what)
        except RayError as e:
            if e.code == Err.TIMEOUT and self.left() <= 0:
                raise Stop() from None
            raise

    # ---- шаги ----
    def choose_belt(self, c: RayClient) -> dict:
        belts = [x for x in c.celestials if x['kind'] == 'belt']
        if not belts:
            raise RayError(Err.NO_TARGET, 'В системе нет поясов астероидов')
        if self.belt:
            b = next((x for x in belts if x['id'] == self.belt or x['name'].lower() == self.belt.lower()), None)
            if not b:
                raise RayError(Err.NO_TARGET, f'Нет пояса «{self.belt}»; есть: ' + ', '.join(f"{x['id']} ({x['name']})" for x in belts))
            return b
        fresh = [b for b in belts if b['id'] not in self.empty_belts]
        if not fresh:
            self.empty_belts.clear()
        return min(fresh or belts, key=c.distance_to)

    async def warp_to_belt(self, c: RayClient) -> None:
        belt = self.choose_belt(c)
        self.log(f"Варп к поясу «{belt['name']}» ({belt['id']}), до него {dist_text(c.distance_to(belt))}")
        try:
            await c.warp_to(belt['id'])
        except RayError as e:
            if e.code == Err.TOO_CLOSE:
                self.log('Пояс рядом, но камней в обзоре нет — беру другой пояс')
                self.empty_belts.add(belt['id'])
                return
            raise
        await self.wait(c, lambda: c.warping, 60, 'начала варпа')
        self.summary['warps'] += 1
        self.log('Варп начался')
        await self.wait(c, lambda: c.me and not c.warping, 300, 'конца варпа')
        self.log(f"Вышел из варпа у «{belt['name']}»; астероидов в обзоре: {len(c.asteroids())}")
        if not c.asteroids():
            self.empty_belts.add(belt['id'])

    async def mine_rock(self, c: RayClient, rock: dict) -> None:
        drills = c.drills()
        if not drills:
            raise RayError(Err.NO_ITEM, 'На корабле нет буров — поставьте бур на станции')
        rng = min((c.type(m.state['type']) or {}).get('range') or 10_000 for m in drills)
        want = rng * 0.8
        rid = rock['id']
        d = c.distance_to(rock)
        self.log(f"Цель: астероид «{rock['name']}» {rid} — {num(rock['qty'])} ед. руды, {dist_text(d)}")

        if d > (c.rules().get('warpMin') or 150_000):
            self.log('Далеко — варп к астероиду')
            await c.warp_to(rid, min(want, 5000))
            await self.wait(c, lambda: c.warping, 60, 'начала варпа')
            await self.wait(c, lambda: c.me and not c.warping, 300, 'конца варпа')
            d = c.distance_to(rid)
        if d > want:
            self.log(f'Сближаюсь: буру нужно {dist_text(rng)}, до камня {dist_text(d)}')
            await c.approach(rid)
            speed = (c.ship.state.get('stats') or {}).get('maxSpeed') or 200
            await self.wait(c, lambda: rid not in c.view or c.distance_to(rid) <= want, max(60, d / speed * 3), 'подлёта к астероиду')
            if rid not in c.view:
                self.log('Астероид пропал из обзора')
                return
            self.log(f'Подлетел: до камня {dist_text(c.distance_to(rid))}')

        if not c.is_locked(rid):
            self.log('Захватываю цель')
            try:
                await c.lock(rid)
            except RayError as e:
                if e.code != Err.TOO_MANY_TARGETS:
                    raise
                for t in c.ship.state.get('targets', []):
                    if t['id'] != rid:
                        await c.unlock(t['id'])
                await self.wait(c, lambda: not c.ship.state.get('targets'), 10, 'снятия захватов')
                await c.lock(rid)
            lock_time = (c.ship.state.get('stats') or {}).get('lockTime') or 2
            await self.wait(c, lambda: c.is_locked(rid) or rid not in c.view, lock_time + 10, 'захвата цели')
            if not c.is_locked(rid):
                self.log('Захват сорвался — астероид пропал')
                return
            self.summary['locked'] += 1
            self.log('Цель захвачена')

        to_start = [m for m in c.drills() if not m.state['active'] or m.state['stopping']]
        for m in to_start:
            await c.activate(m, rid)

        def on():
            return [m for m in c.drills() if m.state['active'] and not m.state['stopping'] and m.state['target'] == rid]
        try:   # буры включаются на следующем тике; какой-то может и не включиться (почему — скажет сообщение игры)
            await self.wait(c, lambda: len(on()) >= len(to_start), 5, 'включения буров')
        except RayError:
            if not on():
                raise
        self.log(f"Буры работают: {len([m for m in c.drills() if m.state['active']])} шт. по «{rock['name']}»")

        # копаем, пока трюм не наберётся, камень не кончится или буры не встанут сами
        await self.wait(c, lambda: c.cargo_fill() >= self.full or rid not in c.view or all(not m.state['active'] for m in c.drills()),
                        15 * 60, 'заполнения трюма')
        cap = c.cargo.state.get('capacity') or 0
        self.log(f'Трюм: {vol_text(c.volume_of(c.cargo))} из {vol_text(cap)} ({pct_text(c.cargo_fill())})')

    async def go_home(self, c: RayClient, home: dict) -> None:
        self.log(f"Трюм заполнен на {pct_text(c.cargo_fill())} — лечу домой, на «{home['name']}»")
        for m in c.modules:
            if m.state['active'] and not m.state['stopping']:
                await c.deactivate(m)
        await c.dock(home['id'])
        await self.wait(c, lambda: c.docked, 600, 'причаливания')
        self.summary['docked'] += 1
        self.summary['trips'] += 1
        self.log(f"Причалил: «{c.station.state['name']}»")

    async def unload(self, c: RayClient) -> None:
        cargo, hangar = c.cargo, c.hangar
        if not cargo or not hangar:
            return
        ore = [it for it in cargo.state.get('items', []) if (c.type(it['type']) or {}).get('cat') == 'ore']
        if not ore:
            return
        what = ', '.join(f"{c.type_name(it['type'])} × {num(it['qty'])}" for it in ore)
        r = await c.move_items(cargo, hangar, [it['id'] for it in ore])
        self.summary['unloaded'] += r['moved']
        self.log(f"Выгрузил руду в ангар: {num(r['moved'])} ед. ({what})")

    async def mine_loop(self, c: RayClient, home: dict) -> None:
        while True:
            self.check()
            if c.docked:
                await self.unload(c)
                if self.once and self.summary['trips'] > 0:
                    self.summary['reason'] = 'рейс сделан'
                    return
                self.log(f"Отстыковываюсь от «{c.station.state['name']}»")
                await c.undock()
                await self.wait(c, lambda: c.in_space, 30, 'выхода в космос')
                self.summary['undocked'] += 1
                self.log('В космосе')
                continue
            await self.wait(c, lambda: c.me, 15, 'своего корабля в обзоре')
            if c.warping:
                self.log('Корабль в варпе — жду выхода')
                await self.wait(c, lambda: c.me and not c.warping, 300, 'конца варпа')
                continue
            if c.cargo_fill() >= self.full:
                await self.go_home(c, home)
                continue
            rocks = sorted((a for a in c.asteroids() if a.get('qty', 0) > 0), key=c.distance_to)
            if not rocks:
                await self.warp_to_belt(c)
                continue
            await self.mine_rock(c, rocks[0])

    async def session(self, c: RayClient) -> None:
        r = await c.login_key(self.key)
        self.log(f"Вошёл по ключу «{r['account']['bot']}»; пилоты аккаунта: " + ', '.join(p['name'] for p in c.pilots))
        p = await c.enter(self.pilot)
        self.summary['pilot'] = p['name']
        if not self.home_id:
            st, hs = c.station, c.home_station()
            self.home_id = st.state['id'] if st else (hs['id'] if hs else None)
        home = c.celestial(self.home_id) if self.home_id else None
        if not home:
            raise RayError(Err.NO_TARGET, 'Не нашёл домашнюю станцию')
        where = f"на станции «{c.station.state['name']}»" if c.docked else 'в космосе'
        self.log(f"Пилот «{p['name']}», {where}; дом — «{home['name']}»")

        def ore_units() -> int:
            items = c.cargo.state.get('items', []) if c.cargo else []
            return sum(it['qty'] for it in items if (c.type(it['type']) or {}).get('cat') == 'ore')
        last = {'ore': ore_units()}

        def on_event(obj, name, data):
            if name == 'changed' and obj is c.cargo:
                n = ore_units()
                if n > last['ore']:
                    self.summary['mined'] += n - last['ore']
                last['ore'] = n
        c.on('event', on_event)
        c.on('notice', lambda text: self.log('Игра: ' + text))

        errors = 0
        while True:
            try:
                await self.mine_loop(c, home)
                return
            except RayError as e:
                if e.code == Err.DISCONNECTED or e.code in FATAL:
                    raise
                errors += 1
                if errors > 20:
                    raise
                self.log(f'Помеха: {e.message} ({e.code}) — начинаю шаг заново')
                await asyncio.sleep(2)

    async def run(self) -> int:
        if not self.key:
            self.log('Нет ключа API: задайте RAY_KEY (в игре: Профиль → Ключи API)')
            return 2
        extra = (', один рейс' if self.once else '') + (f', не дольше {round(self.left())} с' if math.isfinite(self.deadline) else '')
        self.log(f'Шахтёр запущен: {self.url}{extra}; домой при трюме {pct_text(self.full)}')
        backoff, code = 1.0, 0
        while True:
            c = None
            try:
                c = await RayClient.connect(self.url, log=lambda m: self.log('[связь] ' + m))
                backoff = 1.0
                await self.session(c)
                break
            except (Stop, asyncio.CancelledError):
                self.summary['reason'] = self.summary['reason'] or ('остановлен' if self.stopping else 'время вышло')
                break
            except RayError as e:
                if self.stopping or self.left() <= 0:
                    self.summary['reason'] = self.summary['reason'] or ('остановлен' if self.stopping else 'время вышло')
                    break
                if c and c.kicked:
                    self.log('Сервер отключил бота: ' + c.kicked)
                    self.summary['reason'], code = 'отключён сервером', 1
                    break
                if e.code in FATAL:
                    self.log(f'Ошибка: {e.message} ({e.code})')
                    self.summary['reason'], code = e.code, 1
                    break
                self.summary['reconnects'] += 1
                self.log(f'Нет связи или сбой: {e.message} ({e.code}) — переподключаюсь через {backoff:g} с')
                await asyncio.sleep(max(0.0, min(backoff, self.left())))
                backoff = min(backoff * 2, 30.0)
            finally:
                if c:
                    self.summary['sums'] += c.sums
                    self.summary['lost'] += c.lost
                    await c.close()
        s = self.summary
        self.log(f"Итог: вылетов {s['undocked']}, варпов {s['warps']}, захватов {s['locked']}, добыто {s['mined']} ед. руды, "
                 f"причаливаний {s['docked']}, выгружено {s['unloaded']} ед.; полёт сверен с сервером {s['sums']} раз, "
                 f"расхождений {s['lost']}" + (f" — {s['reason']}" if s['reason'] else ''))
        print('СВОДКА ' + json.dumps(s, ensure_ascii=False), flush=True)
        return code


def main() -> int:
    setup_console()
    ap = argparse.ArgumentParser(description='Бот-шахтёр для «Луча». Переменные: RAY_URL, RAY_KEY, RAY_PILOT.')
    ap.add_argument('--url', help=f'адрес сервера (по умолчанию RAY_URL или {DEFAULT_URL})')
    ap.add_argument('--pilot', help='пилот: имя или id (по умолчанию RAY_PILOT или первый, что не ждёт подписки)')
    ap.add_argument('--belt', help='пояс астероидов: id или имя (по умолчанию ближайший)')
    ap.add_argument('--full', type=float, default=0.95, help='с какой заполненности трюма лететь домой (0…1)')
    ap.add_argument('--once', action='store_true', help='один рейс: накопать, причалить, выгрузить — и выйти')
    ap.add_argument('--max-seconds', type=float, default=0, help='выйти через столько секунд')
    miner = Miner(ap.parse_args())
    try:
        return asyncio.run(miner.run())
    except KeyboardInterrupt:
        print('СВОДКА ' + json.dumps(miner.summary, ensure_ascii=False), flush=True)
        return 130


if __name__ == '__main__':
    sys.exit(main())
