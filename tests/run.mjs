// Все проверки по очереди: клиент WebSocket на Python, полёт до бита, MCP-сервер, ИИ-агент с поддельным API,
// сквозная с двумя шахтёрами.
//   npm test            (или node tests/run.mjs; без копии игры проверки с игрой пропускаются)
import { spawn } from 'node:child_process';
import { ROOT, PYTHON, gameDir } from './lib.mjs';

const steps = [
  ['Клиент WebSocket (Python)', PYTHON, ['-m', 'unittest', 'discover', '-s', 'tests', '-p', 'test_*.py']],
  ['Полёт до бита: TypeScript, Python и игра', process.execPath, ['--test', 'tests/flight.test.mjs']],
  ['MCP-сервер', process.execPath, ['--test', 'tests/mcp.test.mjs']],
  ['ИИ-агент (поддельный API)', process.execPath, ['--test', 'tests/agent.test.mjs']],
  ['Язык сообщений: словари, ?lang=', process.execPath, ['--experimental-strip-types', '--experimental-websocket', '--disable-warning=ExperimentalWarning', '--test', 'tests/lang.test.mjs']],
  ['Сквозная: оба шахтёра', process.execPath, ['tests/e2e.mjs']],
];

if (!gameDir()) console.log('Внимание: нет копии игры (RAY_GAME) — проверки с игрой будут пропущены.\n');
const results = [];
for (const [name, cmd, args] of steps) {
  console.log(`\n=== ${name} ===`);
  const t0 = Date.now();
  const code = await new Promise(resolve => {
    const p = spawn(cmd, args, { cwd: ROOT, stdio: 'inherit', env: { ...process.env, PYTHONIOENCODING: 'utf-8', PYTHONUTF8: '1' } });
    p.on('close', resolve);
    p.on('error', e => { console.log('не запустился: ' + e.message); resolve(-1); });
  });
  results.push({ name, ok: code === 0, secs: Math.round((Date.now() - t0) / 1000) });
}
console.log('\n=== Итог ===');
for (const r of results) console.log(`${r.ok ? 'OK    ' : 'ПРОВАЛ'} ${r.name} (${r.secs} с)`);
process.exit(results.every(r => r.ok) ? 0 : 1);
