"""Полёт кораблей — как его считает игра, до бита.

Сервер присылает корабль один раз, дальше — только повороты его курса (приказ, начало варпа, новая предельная скорость);
места и скорости между ними клиент считает сам теми же подшагами, что сервер, и получает те же числа до последнего бита.
Это перевод на Python трёх файлов игры: shared/detmath.js (exp как в fdlibm), shared/motion.js (шаг полёта) и
shared/mirror.js (что пилот знает о космосе вокруг). Копии этих файлов на JavaScript лежат в ts/flight: при любой их
правке в игре этот файл правится вместе с ними (tools/sync-flight.mjs --check скажет, что они изменились).

До бита — значит: числа из JSON сразу становятся float (у Python целые точные, у JavaScript — нет), порядок
действий в каждой формуле — тот же, что в игре, и max/min ведут себя как Math.max/Math.min с нулями разных знаков.
"""
from __future__ import annotations

import math
import struct

TICK = 1                 # секунд мира в тике
SUBSTEPS = 10            # шагов полёта в тике
STEP = TICK / SUBSTEPS
AU = 149597870700.0

# Правила полёта — из данных игры (setting 'rules'), set_rules
GRID = 0.0               # корабль видит другие корабли и астероиды ближе этого, м
WARP_MIN = 0.0
WARP_ALIGN = 0.0
WARP_COS = 1.0
WARP_EXIT = 0.0
WARP_BRAKE = 0.0
APPROACH_RANGE = 0.0


def set_rules(r: dict) -> None:
    global GRID, WARP_MIN, WARP_ALIGN, WARP_COS, WARP_EXIT, WARP_BRAKE, APPROACH_RANGE
    GRID = float(r['grid']); WARP_MIN = float(r['warpMin']); WARP_ALIGN = float(r['warpAlign'])
    WARP_COS = math.cos(float(r['warpCone']) * math.pi / 180)
    WARP_EXIT = float(r['warpExit']); WARP_BRAKE = float(r['warpBrake']); APPROACH_RANGE = float(r['approach'])


class Nav:
    STOP, ALIGN, APPROACH, ORBIT, KEEP, WARP, GOTO = range(7)


# ---------------- e^x как в fdlibm (shared/detmath.js) ----------------
_LN2_HI = 6.93147180369123816490e-01
_LN2_LO = 1.90821492927058770002e-10
_INV_LN2 = 1.44269504088896338700e+00
_P1 = 1.66666666666666019037e-01
_P2 = -2.77777777770155933842e-03
_P3 = 6.61375632143793436117e-05
_P4 = -1.65339022054652515390e-06
_P5 = 4.13813679705723846039e-08
_O_THRESHOLD = 7.09782712893383973096e+02
_U_THRESHOLD = -7.45133219101941108420e+02
_TWOM1000 = 9.33263618503218878990e-302


def _hi_of(x: float) -> int:
    return struct.unpack('>I', struct.pack('>d', x)[:4])[0]


def exp(x: float) -> float:
    """e^x — fdlibm __ieee754_exp строка в строку: те же биты, что у игры на сервере и в браузере."""
    x = float(x)
    hx = _hi_of(x)
    xsb = hx >> 31
    hx &= 0x7fffffff
    if hx >= 0x40862E42:
        if hx >= 0x7ff00000:
            return x if math.isnan(x) else (x if xsb == 0 else 0.0)
        if x > _O_THRESHOLD:
            return math.inf
        if x < _U_THRESHOLD:
            return 0.0
    hi = lo = 0.0
    k = 0
    if hx > 0x3fd62e42:
        if hx < 0x3FF0A2B2:
            hi = x + _LN2_HI if xsb else x - _LN2_HI
            lo = -_LN2_LO if xsb else _LN2_LO
            k = -1 if xsb else 1
        else:
            k = math.trunc(_INV_LN2 * x + (-0.5 if xsb else 0.5))
            hi = x - k * _LN2_HI
            lo = k * _LN2_LO
        x = hi - lo
    elif hx < 0x3e300000:
        return 1 + x
    t = x * x
    c = x - t * (_P1 + t * (_P2 + t * (_P3 + t * (_P4 + t * _P5))))
    if k == 0:
        return 1 - ((x * c) / (c - 2) - x)
    y = 1 - ((lo - (x * c) / (2 - c)) - hi)
    small = k < -1021
    b = bytearray(struct.pack('>d', y))
    h = (struct.unpack('>I', bytes(b[:4]))[0] + ((k + 1000 if small else k) << 20)) & 0xFFFFFFFF
    b[:4] = struct.pack('>I', h)
    y = struct.unpack('>d', bytes(b))[0]
    return y * _TWOM1000 if small else y


def hypot3(x: float, y: float, z: float) -> float:
    return math.sqrt(x * x + y * y + z * z)


# ---------------- Math.max / Math.min с нулями разных знаков ----------------
def _jmax(a: float, b: float) -> float:
    if a > b:
        return a
    if b > a:
        return b
    return b if a == 0 and math.copysign(1.0, a) < 0 else a


def _jmin(a: float, b: float) -> float:
    if a < b:
        return a
    if b < a:
        return b
    return b if a == 0 and math.copysign(1.0, a) > 0 else a


def _clamp(x: float, a: float, b: float) -> float:
    return _jmax(a, _jmin(b, x))


# ---------------- векторы [x, y, z] ----------------
def add(a, b): return [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
def sub(a, b): return [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
def scale(a, k): return [a[0] * k, a[1] * k, a[2] * k]
def dot(a, b): return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
def cross(a, b): return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
def vlen(a): return hypot3(a[0], a[1], a[2])
def dist(a, b): return hypot3(a[0] - b[0], a[1] - b[1], a[2] - b[2])


def norm(a):
    n = vlen(a)
    return [a[0] / n, a[1] / n, a[2] / n] if n > 0 else [0.0, 0.0, 0.0]


def _radius(t) -> float:
    r = t.get('radius')
    return r if r else 0


# ---------------- числа из JSON — в float ----------------
def _fv(v):
    return None if v is None else [float(v[0]), float(v[1]), float(v[2])]


def _fwarp(w):
    if not isinstance(w, dict):
        return w
    out = {}
    for k, v in w.items():
        out[k] = _fv(v) if isinstance(v, list) else (float(v) if isinstance(v, (int, float)) and not isinstance(v, bool) else v)
    return out


def fnav(nav: dict | None) -> dict:
    """Приказ полёта из JSON: числа — float (кроме mode)."""
    if not nav:
        return new_nav()
    out = dict(nav)
    out['mode'] = int(nav.get('mode', 0))
    for k in ('range', 'speed'):
        if out.get(k) is not None:
            out[k] = float(out[k])
    out['dir'] = _fv(nav.get('dir'))
    out['point'] = _fv(nav.get('point'))
    out['warp'] = _fwarp(nav.get('warp'))
    return out


def fentity(e: dict) -> dict:
    """Сущность обзора (корабль, астероид) или её часть: места, скорости и размеры — float."""
    for k in ('pos', 'vel'):
        if e.get(k) is not None:
            e[k] = _fv(e[k])
    for k in ('vmax', 'tau', 'radius'):
        if e.get(k) is not None:
            e[k] = float(e[k])
    if 'nav' in e:
        e['nav'] = fnav(e['nav'])
    return e


def new_nav(mode: int = Nav.STOP) -> dict:
    return {'mode': mode, 'target': None, 'range': 0.0, 'dir': None, 'point': None, 'speed': 1.0, 'warp': None}


# ---------------- полёт (shared/motion.js) ----------------
def desired_velocity(ship: dict, resolve) -> list:
    nav = ship['nav']
    speed = nav.get('speed')
    vmax = ship['vmax'] * (1 if speed is None else speed)
    mode = nav['mode']
    if mode == Nav.ALIGN:
        d = nav.get('dir')
        if nav.get('target') is not None:
            t = resolve(nav['target'])
            if not t:
                return [0.0, 0.0, 0.0]
            d = norm(sub(t['pos'], ship['pos']))
        return scale(d, vmax) if d else [0.0, 0.0, 0.0]
    if mode in (Nav.GOTO, Nav.APPROACH, Nav.KEEP):
        if mode == Nav.GOTO:
            t = {'pos': nav['point'], 'radius': -ship['radius']} if nav.get('point') else None
        else:
            t = resolve(nav.get('target'))
        if not t:
            return [0.0, 0.0, 0.0]
        rel = sub(t['pos'], ship['pos'])
        d = vlen(rel)
        if d < 1e-6:
            return [0.0, 0.0, 0.0]
        want = APPROACH_RANGE if mode == Nav.APPROACH else (0 if mode == Nav.GOTO else nav['range'])
        gap = d - _radius(t) - ship['radius'] - want
        v = _clamp(gap / (4 * ship['tau']), -vmax, vmax)
        if mode != Nav.KEEP and v < 0:
            v = 0
        return scale(rel, v / d)
    if mode == Nav.ORBIT:
        t = resolve(nav.get('target'))
        if not t:
            return [0.0, 0.0, 0.0]
        rel = sub(ship['pos'], t['pos'])
        d = vlen(rel)
        n = scale(rel, 1 / d) if d > 1e-6 else [1.0, 0.0, 0.0]
        err = d - (nav['range'] + _radius(t) + ship['radius'])
        vr = _clamp(-err / (4 * ship['tau']), -vmax, vmax)
        vel = ship['vel']
        tan = sub(vel, scale(n, dot(vel, n)))
        if vlen(tan) < 1:
            tan = cross([0.0, 1.0, 0.0], n)
        if vlen(tan) < 1e-9:
            tan = cross([1.0, 0.0, 0.0], n)
        tan = norm(tan)
        return add(scale(n, vr), scale(tan, math.sqrt(_jmax(0, vmax * vmax - vr * vr))))
    return [0.0, 0.0, 0.0]


def warp_at(w: dict, t: float):
    """Где корабль в варпе в момент t и как быстро летит (после конца — докатывается до точки выхода)."""
    u = _jmax(0, t - w['t0'])
    if u < w['Ta']:
        v = w['v0'] * exp(w['k'] * u)
        s = (v - w['v0']) / w['k']
    elif u < w['Ta'] + w['Tc']:
        v = w['vp']
        s = w['Da'] + w['vp'] * (u - w['Ta'])
    elif u < w['dur']:
        v = w['vp'] * exp(-w['j'] * (u - w['Ta'] - w['Tc']))
        s = w['Da'] + w['Dc'] + (w['vp'] - v) / w['j']
    else:
        e = exp(-(u - w['dur']) / w['tau'])
        v = w['vEnd'] * e
        s = w['D'] + w['vEnd'] * w['tau'] * (1 - e)
    return add(w['from'], scale(w['dir'], s)), scale(w['dir'], v)


def step_ship(ship: dict, dt: float, now: float, resolve, vd=None):
    nav = ship['nav']
    if nav['mode'] == Nav.WARP:
        w = nav['warp']
        t = now + dt
        p, v = warp_at(w, t)
        ship['pos'] = p
        ship['vel'] = v
        if t >= w['t0'] + w['dur']:
            ship['nav'] = new_nav()
            return 'warp-end'
        return None
    if vd is None:
        vd = desired_velocity(ship, resolve)
    k = exp(-dt / ship['tau'])
    c = ship['tau'] * (1 - k)
    pos, vel = ship['pos'], ship['vel']
    for i in range(3):
        dv = vel[i] - vd[i]
        pos[i] += vd[i] * dt + dv * c
        vel[i] = vd[i] + dv * k
    return None


def fly_substep(ships: list, t: float, resolve, ended=None) -> None:
    """Один подшаг полёта многих кораблей: сначала приказанные скорости всех от того, где все они сейчас, потом шаг."""
    vds = [None if s['nav']['mode'] == Nav.WARP else desired_velocity(s, resolve) for s in ships]
    for s, vd in zip(ships, vds):
        if step_ship(s, STEP, t, resolve, vd) == 'warp-end' and ended:
            ended(s)


def motion_hash(s: dict) -> int:
    """Место и скорость корабля одним 32-битным числом (FNV-1a по битам и id) — как у сервера."""
    h = 0x811c9dc5
    b = s['id'].encode('utf-16-le')
    for i in range(0, len(b), 2):
        h = ((h ^ (b[i] | (b[i + 1] << 8))) * 0x01000193) & 0xFFFFFFFF
    for v in (s['pos'], s['vel']):
        for i in range(3):
            x = v[i]
            lo, hi = struct.unpack('<II', struct.pack('<d', 0.0 if x == 0 else float(x)))
            h = ((h ^ lo) * 0x01000193) & 0xFFFFFFFF
            h = ((h ^ hi) * 0x01000193) & 0xFFFFFFFF
    return h


# ---------------- что пилот знает о космосе (shared/mirror.js) ----------------
class Mirror:
    """Корабли и астероиды вокруг, и их полёт — как у сервера. Порядок частей тика — как у сервера (PROTOCOL.md)."""

    def __init__(self) -> None:
        self.entities: dict[str, dict] = {}
        self.by_id: dict[str, dict] = {}
        self.celestials: list[dict] = []
        self.system: dict | None = None
        self.tick = 0
        self.time = 0.0
        self.ready = False
        self.lost = False       # полёт разошёлся с сервером: нужен весь обзор заново (Ship.resync)
        self.self_id: str | None = None

    def resolve(self, oid):
        return self.entities.get(oid) or self.by_id.get(oid)

    def set_system(self, sys: dict) -> None:
        self.system = sys
        for c in sys.get('celestials', []):
            fentity(c)
        self.celestials = sys.get('celestials', [])
        self.by_id = {c['id']: c for c in self.celestials}

    def clear(self) -> None:
        self.entities.clear()
        self.ready = False

    def ships(self) -> list[dict]:
        return [e for e in self.entities.values() if e.get('kind') == 'ship']

    def apply(self, tick: int, time: float, view: dict) -> None:
        if view.get('reset'):
            self.clear()
            self.lost = False
        elif not self.ready:
            self.lost = True
            return
        for oid in view.get('gone') or []:
            self.entities.pop(oid, None)
        if not view.get('reset'):
            if time == self.time + TICK:
                self.fly(view.get('mv') or [])
            else:
                self.lost = True
        for oid in view.get('remove') or []:
            self.entities.pop(oid, None)
        for e in view.get('add') or []:
            self.entities[e['id']] = fentity(e)
        for k in view.get('key') or []:
            e = self.entities.get(k['id'])
            if e is not None:
                e.update(fentity(dict(k)))
        for u in view.get('upd') or []:
            e = self.entities.get(u['id'])
            if e is not None:
                e.update(u)
        self.tick = tick
        self.time = float(time)
        self.ready = True
        if view.get('sum') is not None and view['sum'] != self.sum():
            self.lost = True
        me = self.entities.get(self.self_id) if self.self_id else None
        for e in self.entities.values():
            e['far'] = bool(me) and e is not me and dist(me['pos'], e['pos']) > GRID

    def fly(self, mv: list) -> None:
        ships, at, t0 = self.ships(), {}, self.time
        for m in mv:
            at.setdefault(m[1], []).append(m)

        def turn(i):
            for oid, _, nav, vmax, tau in at.get(i, []):
                s = self.entities.get(oid)
                if s is not None:
                    s['nav'] = fnav(nav)
                    s['vmax'] = float(vmax)
                    s['tau'] = float(tau)

        for i in range(SUBSTEPS):
            turn(i)
            fly_substep(ships, t0 + i * STEP, self.resolve)
        turn(SUBSTEPS)

    def sum(self) -> int:
        h = 0
        for e in self.entities.values():
            if e.get('kind') == 'ship':
                h ^= motion_hash(e)
        return h
