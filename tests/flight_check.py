"""Полёт на Python по тикам, что построил Node (tests/flight.test.mjs): печатает строку «ИТОГ {json}»."""
import json
import os
import struct
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'python'))
from ray_mcp.flight import Mirror, set_rules, exp  # noqa: E402


def bits(x: float) -> str:
    return struct.pack('>d', x).hex()


def main() -> int:
    with open(sys.argv[1], encoding='utf-8') as f:
        sc = json.load(f)
    set_rules(sc['rules'])
    m = Mirror()
    m.set_system(sc['system'])
    m.self_id = 's0'
    sum_mismatch, first_sum = 0, None
    for i, t in enumerate(sc['views']):
        m.apply(t['tick'], t['time'], t['view'])
        if m.sum() != sc['sums'][i]:
            sum_mismatch += 1
            first_sum = first_sum or t['tick']
    end_mismatch = 0
    for e in sc['end']:
        s = m.entities.get(e['id'])
        if not s or any(bits(float(a)) != bits(b) for a, b in zip(e['pos'] + e['vel'], s['pos'] + s['vel'])):
            end_mismatch += 1
    ex = sc['exp']
    exp_mismatch, first_exp = 0, None
    for x, want in zip(ex['args'], ex['bits']):
        got = bits(exp(x))
        if got != want:
            exp_mismatch += 1
            first_exp = first_exp or f'e^{x!r}: {got} вместо {want}'
    print('ИТОГ ' + json.dumps({'ticks': len(sc['views']), 'ships': len(sc['end']), 'lost': m.lost, 'sumMismatch': sum_mismatch,
                                'firstSum': first_sum, 'endMismatch': end_mismatch, 'expMismatch': exp_mismatch,
                                'expTotal': len(ex['args']), 'firstExp': first_exp}, ensure_ascii=False), flush=True)
    return 0


if __name__ == '__main__':
    sys.exit(main())
