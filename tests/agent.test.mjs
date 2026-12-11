// Проверка ИИ-агента (python/examples/llm_agent.py) без настоящего Anthropic API: поддельный сервер /v1/messages
// отвечает заранее написанными ходами, агент исполняет инструменты в игре в памяти.
//   npm test -- agent          (нужна копия игры: RAY_GAME или ../ray/eva/game)
// @category server
import './guard.mjs';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { gameDir, startGame, makeAccount, run, summaryOf, oreOf, PYTHON } from './lib.mjs';

// агенту нужен SDK Anthropic (pip install anthropic); без него проверки пропускаются
const NO_SDK = spawnSync(PYTHON, ['-c', 'import anthropic']).status !== 0 && 'нет SDK Anthropic у ' + PYTHON + ' (pip install anthropic)';
// без чужих ключей и профилей `ant auth login`: пустая папка настроек
const NO_CREDS = { ANTHROPIC_API_KEY: '', ANTHROPIC_AUTH_TOKEN: '', ANTHROPIC_PROFILE: '', ANTHROPIC_CONFIG_DIR: path.join(os.tmpdir(), 'ray_mcp-no-anthropic-config') };

/** Поддельный Messages API: отдаёт ответы по очереди, запоминает запросы. Первый запрос получает 529 (проверка повтора). */
async function fakeApi(script) {
  const requests = [];
  let overloaded = false;
  const server = http.createServer((req, res) => {
    let body = '';
    req.setEncoding('utf8');
    req.on('data', d => { body += d; });
    req.on('end', () => {
      if (!overloaded) {
        overloaded = true;
        res.writeHead(529, { 'content-type': 'application/json', 'retry-after': '1' });
        return res.end(JSON.stringify({ type: 'error', error: { type: 'overloaded_error', message: 'Overloaded' } }));
      }
      const parsed = JSON.parse(body);
      requests.push({ url: req.url, headers: req.headers, body: parsed });
      const step = script[Math.min(requests.length - 1, script.length - 1)];
      res.writeHead(200, { 'content-type': 'application/json' });
      res.end(JSON.stringify({
        id: 'msg_' + requests.length, type: 'message', role: 'assistant', model: parsed.model,
        content: step.content, stop_reason: step.stop, stop_sequence: null,
        usage: { input_tokens: 1000, output_tokens: 50, cache_read_input_tokens: 0, cache_creation_input_tokens: 0 },
      }));
    });
  });
  await new Promise(r => server.listen(0, '127.0.0.1', r));
  return { url: `http://127.0.0.1:${server.address().port}`, requests, close: () => new Promise(r => server.close(r)) };
}

const thinking = { type: 'thinking', thinking: 'Сначала узнаю, где корабль.', signature: 'sig-тест' };
const SCRIPT = [
  { stop: 'tool_use', content: [thinking, { type: 'text', text: 'Смотрю состояние.' }, { type: 'tool_use', id: 'toolu_01', name: 'status', input: {} }] },
  { stop: 'tool_use', content: [{ type: 'text', text: 'Отстыковываюсь и смотрю пояса.' },
    { type: 'tool_use', id: 'toolu_02', name: 'undock', input: {} },
    { type: 'tool_use', id: 'toolu_03', name: 'look_around', input: { kind: 'belt', limit: 2 } }] },
  { stop: 'tool_use', content: [{ type: 'tool_use', id: 'toolu_04', name: 'lock', input: { target: 'нет-такой-цели' } }] },
  { stop: 'end_turn', content: [{ type: 'text', text: 'Пока всё.' }] },
];

test('ИИ-агент: ходы модели → инструменты в игре; заголовки, модель, история только дописывается', { skip: (!gameDir() && 'нет копии игры (RAY_GAME)') || NO_SDK, timeout: 120_000 }, async () => {
  const g = await startGame();
  const acc = await makeAccount(g.wsUrl, { keyName: 'агент' });
  const api = await fakeApi(SCRIPT);
  try {
    const r = await run(PYTHON, ['python/examples/llm_agent.py', '--max-steps', String(SCRIPT.length), '--goal', 'выйди в космос'], {
      timeout: 90_000,
      env: { ...NO_CREDS, RAY_URL: g.wsUrl, RAY_KEY: acc.key, RAY_PILOT: '', ANTHROPIC_BASE_URL: api.url, ANTHROPIC_API_KEY: 'test-not-a-real-key', RAY_AI_MODEL: '', RAY_AI_EFFORT: '' },
    });
    if (r.code !== 0) console.log(r.out + r.err);
    assert.equal(r.code, 0, 'агент завершился без ошибки');
    const s = summaryOf(r.out);
    console.log('  СВОДКА', JSON.stringify(s));
    assert.equal(s.steps, SCRIPT.length);
    assert.equal(s.tool_calls, 4);
    assert.equal(s.tool_errors, 1, 'lock несуществующей цели — ошибка инструмента');
    assert.equal(s.model, 'claude-opus-5-5');

    const reqs = api.requests;
    assert.equal(reqs.length, SCRIPT.length);
    const h = reqs[0].headers;
    assert.match(reqs[0].url, /^\/v1\/messages(\?|$)/);
    // ключ — заголовком x-api-key или Authorization: Bearer (так шлёт SDK 2.x)
    assert.ok(h['x-api-key'] === 'test-not-a-real-key' || h.authorization === 'Bearer test-not-a-real-key', 'ключ в запросе');
    assert.ok(h['anthropic-version'], 'заголовок anthropic-version (ставит SDK)');
    assert.match(h['anthropic-beta'] || '', /server-side-fallback-2026-07-01/);
    assert.match(h['content-type'], /application\/json/);
    const b0 = reqs[0].body;
    assert.equal(b0.model, 'claude-opus-5-5');
    assert.equal(b0.fallbacks, 'default', 'подмена модели при отказе');
    assert.deepEqual(b0.output_config, { effort: 'medium' });
    assert.ok(!('thinking' in b0), 'у claude-opus-5-5 размышления всегда включены — параметр не нужен');
    assert.ok(b0.max_tokens >= 1024);
    for (const k of ['temperature', 'top_p', 'top_k']) assert.ok(!(k in b0), 'нет ' + k);
    const names = b0.tools.map(t => t.name);
    for (const n of ['status', 'look_around', 'undock', 'dock', 'warp_to', 'approach', 'orbit', 'stop', 'lock', 'activate_drills', 'deactivate_modules', 'cargo'])
      assert.ok(names.includes(n), 'инструмент ' + n);
    for (const t of b0.tools) assert.equal(t.input_schema.type, 'object');
    assert.match(b0.messages[0].content, /выйди в космос/);

    // история только дописывается: каждый запрос начинается с предыдущего целиком
    for (let i = 1; i < reqs.length; i++) {
      const prev = reqs[i - 1].body.messages, cur = reqs[i].body.messages;
      assert.deepEqual(cur.slice(0, prev.length), prev, `запрос ${i + 1} продолжает запрос ${i}`);
    }
    // ответ модели возвращён как есть (с блоком thinking), результаты всех инструментов — одним сообщением
    const m1 = reqs[1].body.messages;
    assert.deepEqual(m1[1], { role: 'assistant', content: SCRIPT[0].content });
    assert.equal(m1[2].content[0].tool_use_id, 'toolu_01');
    assert.match(m1[2].content[0].content, /Пилот: /);
    const m2 = reqs[2].body.messages.at(-1).content;
    assert.deepEqual(m2.map(x => x.tool_use_id), ['toolu_02', 'toolu_03']);
    assert.match(m2[0].content, /в космосе/);
    assert.match(m2[1].content, /yarilo\.b\d · пояс/);
    const m3 = reqs[3].body.messages.at(-1).content[0];
    assert.equal(m3.is_error, true);
    assert.match(m3.content, /Ошибка \[no_target\]/);

    // в игре: пилот в космосе, игрок видел приказ агента
    assert.equal(oreOf(g.game, acc.pilots[0].id).inSpace, true, 'корабль в космосе');
    assert.ok(acc.player.events.some(e => e.name === 'acted' && e.data.by === 'агент' && e.data.method === 'undock'), 'игрок видит приказ агента');
  } finally {
    await api.close();
    acc.player.close();
    await g.close();
  }
});

test('ИИ-агент: без ключей — внятный отказ, без сети', { skip: NO_SDK, timeout: 30_000 }, async () => {
  const r = await run(PYTHON, ['python/examples/llm_agent.py', '--max-steps', '1'], {
    timeout: 20_000, env: { ...NO_CREDS, RAY_KEY: 'ray_x', RAY_URL: 'ws://127.0.0.1:9/ws' },
  });
  assert.equal(r.code, 2);
  assert.match(r.out + r.err, /ant auth login.*ANTHROPIC_API_KEY/);
});
