// Бот-шахтёр из командной строки: тот же шахтёр, что в библиотеке (ts/src/miner.ts), на одном пилоте.
//
//   RAY_URL=ws://localhost:8773/ws RAY_KEY=ray_… node --experimental-strip-types --experimental-websocket ts/examples/miner.ts
//
// Ключи: --pilot ИМЯ (или RAY_PILOT; без него — первый пилот аккаунта), --belt ID (пояс; без него — ближайший),
// --full 0.95 (с какой заполненности трюма лететь домой), --once (один рейс и выход), --max-seconds N (выйти через N с).
// В конце печатает строку «СВОДКА {json}» — её читают тесты.
import { DEFAULT_URL, env } from '../src/client.ts';
import { Miner } from '../src/miner.ts';
import { makeLog, parseArgs } from '../src/format.ts';

const HELP = `Бот-шахтёр для «Луча».
Переменные: RAY_URL (адрес, по умолчанию ${DEFAULT_URL}), RAY_KEY (ключ API), RAY_PILOT (пилот).
Ключи: --pilot ИМЯ, --belt ID, --full 0.95, --once, --max-seconds N, --url АДРЕС`;

const args = parseArgs(process.argv.slice(2));
if (args.help) { console.log(HELP); process.exit(0); }
const str = (k: string) => (typeof args[k] === 'string' ? (args[k] as string) : undefined);

const miner = new Miner({
  url: str('url') || env('RAY_URL') || DEFAULT_URL,
  pilot: str('pilot'),
  belt: str('belt'),
  full: Number(args.full) || 0.95,
  once: Boolean(args.once),
  maxSeconds: Number(args['max-seconds']) || 0,
  log: makeLog(),
});
process.on('SIGINT', () => miner.stop());
const { code, summary } = await miner.run();
console.log('СВОДКА ' + JSON.stringify(summary));
process.exit(code);
