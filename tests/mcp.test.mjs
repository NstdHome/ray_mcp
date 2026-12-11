// Проверка MCP-сервера (ts/mcp/server.ts): JSON-RPC по stdio против игры в памяти.
//   npm test -- mcp          (нужна копия игры: RAY_GAME или ../ray/eva/game)
// @category server
import './guard.mjs';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { gameDir, startGame, makeAccount, NODE_TS, ROOT } from './lib.mjs';

/** Клиент MCP по stdio: request() ждёт ответ по id, notify() — без ответа. */
function mcpClient(env) {
  const p = spawn(NODE_TS[0], [...NODE_TS.slice(1), 'ts/mcp/server.ts'], { cwd: ROOT, env: { ...process.env, ...env }, stdio: ['pipe', 'pipe', 'pipe'] });
  const pending = new Map(), stray = [];
  let buf = '', stderr = '', nextId = 1;
  p.stdout.setEncoding('utf8'); p.stderr.setEncoding('utf8');
  p.stderr.on('data', d => { stderr += d; });
  p.stdout.on('data', d => {
    buf += d;
    let nl;
    while ((nl = buf.indexOf('\n')) >= 0) {
      const line = buf.slice(0, nl); buf = buf.slice(nl + 1);
      if (!line.trim()) continue;
      const msg = JSON.parse(line);   // всё в stdout — JSON-RPC, иначе тест упадёт здесь
      const r = pending.get(msg.id);
      if (r) { pending.delete(msg.id); r(msg); } else stray.push(msg);
    }
  });
  const send = m => p.stdin.write(JSON.stringify(m) + '\n');
  return {
    proc: p, stray, get stderr() { return stderr; },
    request(method, params, timeout = 30_000) {
      const id = nextId++;
      return new Promise((resolve, reject) => {
        const t = setTimeout(() => reject(new Error('нет ответа на ' + method + '\n' + stderr)), timeout);
        pending.set(id, m => { clearTimeout(t); resolve(m); });
        send({ jsonrpc: '2.0', id, method, ...(params ? { params } : {}) });
      });
    },
    notify(method, params) { send({ jsonrpc: '2.0', method, ...(params ? { params } : {}) }); },
    sendRaw(text) { p.stdin.write(text + '\n'); },
    close() { p.stdin.end(); return new Promise(r => p.on('close', r)); },
  };
}

const text = r => r.result.content.map(c => c.text).join('\n');

test('MCP: initialize, tools/list, status, look_around, undock, dock — и ошибки по правилам', { skip: !gameDir() && 'нет копии игры (RAY_GAME)', timeout: 120_000 }, async () => {
  const g = await startGame();
  const acc = await makeAccount(g.wsUrl, { keyName: 'claude' });
  const m = mcpClient({ RAY_URL: g.wsUrl, RAY_KEY: acc.key, RAY_PILOT: acc.pilots[0].name });
  try {
    const init = await m.request('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'тест', version: '1' } });
    assert.equal(init.result.protocolVersion, '2025-06-18');
    assert.equal(init.result.serverInfo.name, 'ray_mcp');
    assert.ok(init.result.capabilities.tools);
    m.notify('notifications/initialized');

    const list = await m.request('tools/list');
    const names = list.result.tools.map(t => t.name);
    for (const n of ['status', 'look_around', 'undock', 'dock', 'warp_to', 'approach', 'orbit', 'stop', 'lock', 'activate_drills', 'deactivate_modules', 'cargo'])
      assert.ok(names.includes(n), 'есть инструмент ' + n);
    for (const t of list.result.tools) assert.equal(t.inputSchema.type, 'object', t.name);

    const st = await m.request('tools/call', { name: 'status', arguments: {} });
    assert.equal(st.result.isError, false, text(st));
    assert.match(text(st), /Пилот: /);
    assert.match(text(st), /на станции/);
    assert.match(text(st), /Трюм: /);
    console.log('  status →\n' + text(st).replace(/^/gm, '    '));

    const look = await m.request('tools/call', { name: 'look_around', arguments: { kind: 'belt', limit: 3 } });
    assert.match(text(look), /yarilo\.b\d · пояс/);

    const up = await m.request('tools/call', { name: 'undock', arguments: {} });
    assert.match(text(up), /в космосе/, text(up));
    assert.ok(acc.player.events.some(e => e.name === 'acted' && e.data.by === 'claude' && e.data.method === 'undock'), 'игрок видит приказ бота');

    const rocks = await m.request('tools/call', { name: 'look_around', arguments: { kind: 'station', limit: 2 } });
    assert.match(text(rocks), /yarilo\.st1 · станция/);

    const dock = await m.request('tools/call', { name: 'dock', arguments: {} });
    assert.match(text(dock), /Причалили|Курс/, text(dock));
    const w = await m.request('tools/call', { name: 'wait', arguments: { seconds: 5 } });
    assert.match(text(w), /на станции/, text(w));

    const bad = await m.request('tools/call', { name: 'lock', arguments: { target: 'нет-такого' } });
    assert.equal(bad.result.isError, true);
    assert.match(text(bad), /Ошибка/);
    const noTool = await m.request('tools/call', { name: 'fly_to_moon', arguments: {} });
    assert.equal(noTool.error.code, -32602);
    const noMethod = await m.request('resources/list');
    assert.equal(noMethod.error.code, -32601);
    assert.deepEqual((await m.request('ping')).result, {});
    m.sendRaw('{не json');
    await new Promise(r => setTimeout(r, 200));
    assert.ok(m.stray.some(x => x.error?.code === -32700), 'ошибка разбора — ответ с id null');
  } finally {
    await m.close();
    acc.player.close();
    await g.close();
  }
});

test('MCP: без ключа — понятная ошибка в ответе инструмента, сервер жив', { timeout: 30_000 }, async () => {
  const m = mcpClient({ RAY_URL: 'ws://127.0.0.1:9/ws', RAY_KEY: '' });
  try {
    await m.request('initialize', { protocolVersion: '2099-01-01', capabilities: {}, clientInfo: { name: 'тест', version: '1' } }).then(r => {
      assert.ok(['2025-11-25', '2025-06-18'].includes(r.result.protocolVersion), 'незнакомая версия → своя последняя');
    });
    const st = await m.request('tools/call', { name: 'status', arguments: {} });
    assert.equal(st.result.isError, true);
    assert.match(text(st), /RAY_KEY/);
  } finally {
    await m.close();
  }
});
