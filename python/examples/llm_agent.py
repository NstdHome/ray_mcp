"""ИИ-агент: модель Claude летает на корабле через инструменты (те же, что у MCP-сервера: status, look_around, undock,
dock, warp_to, approach, orbit, stop, lock, activate_drills, deactivate_modules, cargo, unload, wait).
Anthropic Messages API через официальный SDK (pip install anthropic), цикл вызова инструментов — свой.

    ant auth login        # или задайте ANTHROPIC_API_KEY
    RAY_URL=ws://localhost:8773/ws RAY_KEY=ray_… python python/examples/llm_agent.py --goal "добывай руду и вози на станцию"

Доступ к API SDK находит сам: ANTHROPIC_API_KEY, ANTHROPIC_AUTH_TOKEN или профиль `ant auth login`.
Переменные: RAY_AI_MODEL (модель, по умолчанию claude-opus-5-5), RAY_AI_EFFORT (low | medium | high | xhigh | max,
по умолчанию medium), ANTHROPIC_BASE_URL (другой адрес API), RAY_URL, RAY_KEY, RAY_PILOT — как у остальных ботов.
Ключи: --goal ТЕКСТ, --max-steps N (сколько ответов модели, по умолчанию 200), --max-seconds N, --pilot ИМЯ.

Каждый ответ модели стоит денег: следите за --max-steps. Игрок видит все приказы агента в игре.
"""
from __future__ import annotations

import argparse
import asyncio
import json
import math
import sys
import time
from pathlib import Path

try:
    import anthropic
except ImportError:
    print('Для ИИ-агента нужен SDK Anthropic: pip install anthropic', file=sys.stderr)
    sys.exit(2)

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))   # ray_mcp без установки

from ray_mcp import RayClient, RayError, Err, env, DEFAULT_URL     # noqa: E402
from ray_mcp.tools import ShipTools, TOOLS                          # noqa: E402
from ray_mcp.fmt import setup_console, make_log                    # noqa: E402

DEFAULT_MODEL = 'claude-opus-5-5'
DEFAULT_EFFORT = 'medium'   # глубина размышлений; у claude-opus-5-5 по умолчанию тоже medium — задана явно
# Модели, у которых сервер сам переспрашивает другую модель, если эта отказалась (server-side fallbacks)
FALLBACK_MODELS = {'claude-fable-5-2', 'claude-fable-5-1', 'claude-opus-5-5', 'claude-opus-5', 'claude-sonnet-5-5'}
DEFAULT_GOAL = 'добывай руду и вози на станцию'
MAX_MESSAGES = 80   # длиннее — начать разговор заново с целью и состоянием (историю не правим: только дописываем)

SYSTEM = """Ты — автопилот корабля в космической игре «Луч». Управляешь кораблём только через инструменты.
- Начни со status. id целей бери из look_around; не выдумывай их.
- Приказы исполняются на следующем тике (раз в секунду). После warp_to, approach и dock жди через wait, а не спрашивай status в цикле.
- Добыча руды: undock → look_around kind=belt → warp_to к поясу → wait → look_around kind=asteroid → approach к ближайшему астероиду
  (буру нужно ближе 12 км) → lock → activate_drills → wait по 60–120 с, пока трюм не наполнится → dock (домой) → wait → unload → снова.
- Если инструмент вернул ошибку — прочитай её и исправь шаг, не повторяй то же самое.
- Пиши коротко: одна фраза о том, что делаешь и зачем. Игрок видит твои приказы в игре."""


class Agent:
    def __init__(self, opts):
        self.log = make_log()
        self.goal = opts.goal
        self.max_steps = opts.max_steps
        self.deadline = time.monotonic() + opts.max_seconds if opts.max_seconds else math.inf
        self.pilot = opts.pilot or env('RAY_PILOT')
        self.url = opts.url or env('RAY_URL') or DEFAULT_URL
        self.model = env('RAY_AI_MODEL') or DEFAULT_MODEL
        self.effort = env('RAY_AI_EFFORT') or DEFAULT_EFFORT
        self.api: anthropic.AsyncAnthropic | None = None
        self.client: RayClient | None = None
        self.tools: ShipTools | None = None
        self.usage = {'input_tokens': 0, 'output_tokens': 0, 'cache_read_input_tokens': 0}
        self.summary = {'steps': 0, 'tool_calls': 0, 'tool_errors': 0, 'reason': ''}

    async def connect(self) -> None:
        """Соединение с игрой: войти по ключу и пилотом; при разрыве — заново (корабль ждёт в игре ~2 минуты)."""
        for attempt in range(5):
            try:
                c = await RayClient.connect(self.url, log=lambda m: self.log('[связь] ' + m))
                await c.login_key()
                p = await c.enter(self.pilot)
                self.client = c
                if self.tools:
                    self.tools.client = c
                else:
                    self.tools = ShipTools(c)
                self.log(f"Пилот «{p['name']}», модель {self.model}")
                return
            except RayError as e:
                if e.code in (Err.BAD_KEY, Err.KEY_DENIED, Err.NO_PILOT, Err.BAD_REQUEST):
                    raise
                self.log(f'Нет связи с игрой ({e.message}) — снова через {2 ** attempt} с')
                await asyncio.sleep(2 ** attempt)
        raise RayError(Err.DISCONNECTED, 'Игра недоступна')

    def fresh_start(self, note: str = '') -> list[dict]:
        text = f'Цель: {self.goal}\n\n' + (note + '\n\n' if note else '') + 'Сейчас:\n' + self.tools.status()
        return [{'role': 'user', 'content': text}]

    async def run_tool(self, name: str, args: dict) -> tuple[str, bool]:
        if self.client is None or self.client.closed:
            await self.connect()
        try:
            return await self.tools.run(name, args), False
        except RayError as e:
            return f'Ошибка [{e.code}]: {e.message}', True

    async def ask(self, messages: list):
        """Один ответ модели. Начало разговора кэшируется (cache_control); у моделей с подменой при отказе сервер сам
        переспрашивает другую модель (fallbacks: "default")."""
        params = dict(model=self.model, max_tokens=16000, system=SYSTEM, tools=TOOLS, messages=messages,
                      cache_control={'type': 'ephemeral'}, output_config={'effort': self.effort})
        if self.model in FALLBACK_MODELS:
            return await self.api.beta.messages.create(betas=['server-side-fallback-2026-07-01'], fallbacks='default', **params)
        return await self.api.messages.create(**params)

    async def run(self) -> int:
        no_access = 'Нет доступа к Anthropic API: войдите командой `ant auth login` или задайте ANTHROPIC_API_KEY'
        try:
            # ключ, токен или профиль `ant auth login` — SDK находит сам; ANTHROPIC_BASE_URL — тоже
            self.api = anthropic.AsyncAnthropic(max_retries=4)
        except anthropic.CredentialsError as e:
            self.log(f'{no_access} ({e})')
            return 2
        if not (self.api.api_key or self.api.auth_token or self.api.credentials):
            self.log(no_access)
            return 2
        if not env('RAY_KEY'):
            self.log('Нет ключа игры: задайте RAY_KEY (в игре: Профиль → Ключи API)')
            return 2
        await self.connect()
        self.log(f'Цель: {self.goal}')
        messages = self.fresh_start()
        code = 0
        try:
            while True:
                if self.summary['steps'] >= self.max_steps:
                    self.summary['reason'] = f'достигнут предел ответов модели ({self.max_steps})'
                    break
                if time.monotonic() >= self.deadline:
                    self.summary['reason'] = 'время вышло'
                    break
                try:
                    resp = await self.ask(messages)
                except anthropic.AuthenticationError:
                    self.log('Anthropic API не принял доступ: войдите заново (`ant auth login`) или проверьте ANTHROPIC_API_KEY')
                    self.summary['reason'], code = 'нет доступа к API', 2
                    break
                except anthropic.RateLimitError as e:
                    self.log(f'Предел запросов к API, и повторы не помогли: {e.message}')
                    self.summary['reason'], code = 'предел запросов к API', 1
                    break
                except anthropic.APIStatusError as e:
                    self.log(f'Ошибка API {e.status_code}: {e.message}')
                    self.summary['reason'], code = 'ошибка API', 1
                    break
                except anthropic.APIConnectionError as e:
                    self.log(f'Нет связи с Anthropic API: {e}')
                    self.summary['reason'], code = 'нет связи с API', 1
                    break
                self.summary['steps'] += 1
                for k in self.usage:
                    self.usage[k] += getattr(resp.usage, k, 0) or 0
                messages.append({'role': 'assistant', 'content': resp.content})   # как пришло, вместе с блоками thinking
                for b in resp.content:
                    if b.type == 'text' and b.text.strip():
                        self.log('ИИ: ' + b.text.strip())
                stop = resp.stop_reason
                if stop == 'tool_use':
                    results = []
                    for b in resp.content:
                        if b.type != 'tool_use':
                            continue
                        args = b.input if isinstance(b.input, dict) else {}
                        self.log(f"→ {b.name}({json.dumps(args, ensure_ascii=False)})")
                        out, is_error = await self.run_tool(b.name, args)
                        self.summary['tool_calls'] += 1
                        self.summary['tool_errors'] += int(is_error)
                        self.log('← ' + out.split('\n')[0])
                        results.append({'type': 'tool_result', 'tool_use_id': b.id, 'content': out, **({'is_error': True} if is_error else {})})
                    messages.append({'role': 'user', 'content': results})   # результаты всех инструментов — одним сообщением
                elif stop == 'refusal':
                    d = resp.stop_details
                    self.log('Модель отказалась продолжать' + (f': {d.category or ""} {d.explanation or ""}'.rstrip() if d else ''))
                    self.summary['reason'] = 'отказ модели'
                    break
                elif stop == 'pause_turn':
                    continue
                else:   # end_turn, max_tokens: модель остановилась — цель бесконечная, напомним и дадим свежее состояние
                    await asyncio.sleep(3)
                    if self.client.closed:
                        await self.connect()
                    messages.append({'role': 'user', 'content': 'Продолжай к цели. Сейчас:\n' + self.tools.status()})
                if len(messages) > MAX_MESSAGES and messages[-1]['role'] == 'user':
                    self.log('Разговор длинный — начинаю новый с целью и текущим состоянием')
                    messages = self.fresh_start('Это продолжение: ты уже летал, продолжай с того, что есть.')
        except asyncio.CancelledError:
            self.summary['reason'] = 'остановлен'
        finally:
            if self.client:
                await self.client.close()
            await self.api.close()
        u = self.usage
        self.log(f"Итог: ответов модели {self.summary['steps']}, вызовов инструментов {self.summary['tool_calls']} "
                 f"(ошибок {self.summary['tool_errors']}); токены: вход {u['input_tokens']}, из кэша {u['cache_read_input_tokens']}, "
                 f"выход {u['output_tokens']}" + (f" — {self.summary['reason']}" if self.summary['reason'] else ''))
        print('СВОДКА ' + json.dumps({**self.summary, 'usage': u, 'model': self.model}, ensure_ascii=False), flush=True)
        return code


def main() -> int:
    setup_console()
    ap = argparse.ArgumentParser(description='ИИ-агент для «Луча»: Claude управляет кораблём через инструменты.')
    ap.add_argument('--goal', default=DEFAULT_GOAL, help=f'цель агента (по умолчанию «{DEFAULT_GOAL}»)')
    ap.add_argument('--max-steps', type=int, default=200, help='сколько ответов модели самое большее')
    ap.add_argument('--max-seconds', type=float, default=0, help='выйти через столько секунд')
    ap.add_argument('--pilot', help='пилот: имя или id (по умолчанию RAY_PILOT или первый)')
    ap.add_argument('--url', help=f'адрес игры (по умолчанию RAY_URL или {DEFAULT_URL})')
    agent = Agent(ap.parse_args())
    try:
        return asyncio.run(agent.run())
    except KeyboardInterrupt:
        return 130
    except RayError as e:
        print(f'Ошибка: {e.message} ({e.code})', file=sys.stderr)
        return 1


if __name__ == '__main__':
    sys.exit(main())
