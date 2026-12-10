"""Мелочи для вывода: время в логе, расстояния и объёмы по-русски (как ts/src/format.ts)."""
from __future__ import annotations

import math
import os
import sys
import time

AU = 149_597_870_700


def setup_console() -> None:
    """Русский текст в консоли и в трубе: в окне консоли Python и так пишет Unicode; вывод в трубу или файл — в UTF-8
    (как у Node), если кодировку не задали явно (PYTHONIOENCODING); то, что не кодируется, — «?», а не падение."""
    explicit = bool(os.environ.get('PYTHONIOENCODING'))
    for s in (sys.stdout, sys.stderr):
        try:
            if not explicit and not s.isatty():
                s.reconfigure(encoding='utf-8', errors='replace')
            else:
                s.reconfigure(errors='replace')
        except (AttributeError, ValueError, OSError):
            pass


def make_log(prefix: str = '', stream=None):
    """Лог с временем: «12:03:07 Варп к поясу…». stream — куда писать (по умолчанию stdout)."""
    def log(msg: str) -> None:
        print(time.strftime('%H:%M:%S') + ' ' + prefix + msg, file=stream or sys.stdout, flush=True)
    return log


def num(x: float, digits: int = 0) -> str:
    """Число по-русски: пробел между тысячами, запятая в дробях («415 377», «12,4»)."""
    s = f'{x:,.{digits}f}'.replace(',', ' ').replace('.', ',')
    if digits and ',' in s:
        s = s.rstrip('0').rstrip(',')
    return s


def dist_text(m: float) -> str:
    """Расстояние по-человечески: «850 м», «12,4 км», «415 377 км», «1,25 а.е.»."""
    if not math.isfinite(m):
        return '—'
    if m < 1000:
        return num(round(m)) + ' м'
    if m < 100_000:
        return num(m / 1000, 1) + ' км'
    if m < 0.05 * AU:
        return num(round(m / 1000)) + ' км'
    return num(m / AU, 2) + ' а.е.'


def vol_text(v: float) -> str:
    return num(v, 1) + ' м³'


def pct_text(x: float) -> str:
    return num(round(x * 100)) + ' %'
