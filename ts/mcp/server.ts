// MCP-сервер: корабль пилота «Луча» как набор инструментов для ИИ (Claude Code, Claude Desktop и других клиентов MCP).
// Транспорт — stdio: JSON-RPC 2.0, по сообщению в строке. Методы: initialize, ping, tools/list, tools/call;
// уведомления (notifications/*) молча принимаются. В stdout — только протокол, журнал — в stderr.
//
//   RAY_URL=ws://localhost:8773/ws RAY_KEY=ray_… RAY_PILOT=Имя \
//     node --experimental-strip-types --experimental-websocket ts/mcp/server.ts
//
// С игрой соединяется при первом вызове инструмента и переподключается, если связь пропала.
import { RayClient, RayError, env, DEFAULT_URL } from '../src/client.ts';
import { ShipTools, TOOLS } from '../src/tools.ts';
import { makeLog } from '../src/format.ts';

const log = makeLog('[ray-mcp] ', line => process.stderr.write(line + '\n'));
const URL = env('RAY_URL') || DEFAULT_URL;
const KEY = env('RAY_KEY');
const PILOT = env('RAY_PILOT');
const SERVER_INFO = { name: 'ray_mcp', title: 'Луч: корабль пилота', version: '0.1.0' };
const VERSIONS = ['2024-11-05', '2025-03-26', '2025-06-18', '2025-11-25'];
const INSTRUCTIONS = 'Инструменты управляют кораблём пилота в космической игре «Луч». Начинай со status; id целей бери из look_around. '
  + 'Добыча: undock → warp_to к поясу (kind=belt) → approach к астероиду ближе 12 км → lock → activate_drills → wait, пока трюм не наполнится → dock → unload. '
  + 'Приказы исполняются на следующем тике (раз в секунду): после варпа, подлёта и причаливания — wait.';

let client: RayClient | null = null;
let tools: ShipTools | null = null;
let connecting: Promise<ShipTools> | null = null;

/** Соединение с игрой: есть — отдать, нет — открыть, войти по ключу и пилотом. */
async function ship(): Promise<ShipTools> {
  if (tools && client && !client.closed) return tools;
  if (connecting) return connecting;
  connecting = (async () => {
    if (!KEY) throw new RayError('bad_request', 'Нет ключа API: задайте RAY_KEY в настройках MCP-сервера (ключ делается в игре: Профиль → Ключи API)');
    log(`Соединяюсь с ${URL}`);
    const c = await RayClient.connect(URL, { log });
    try {
      await c.loginKey(KEY);
      const p = await c.enter(PILOT);
      log(`Вошёл пилотом «${p.name}»`);
    } catch (e) {
      await c.close();
      throw e;
    }
    c.on('close', (code: number, reason: string) => log(`Связь с игрой закрыта (${code}${reason ? ', ' + reason : ''})`));
    client = c;
    tools = new ShipTools(c);
    return tools;
  })();
  try { return await connecting; } finally { connecting = null; }
}

type Id = string | number;
const write = (msg: unknown): void => { process.stdout.write(JSON.stringify(msg) + '\n'); };
const reply = (id: Id, result: unknown): void => write({ jsonrpc: '2.0', id, result });
const replyError = (id: Id | null, code: number, message: string): void => write({ jsonrpc: '2.0', id, error: { code, message } });

async function handle(msg: any): Promise<void> {
  if (!msg || typeof msg !== 'object' || Array.isArray(msg)) return replyError(null, -32600, 'Invalid Request');
  if ('result' in msg || 'error' in msg) return;          // ответ клиента на наш запрос — мы их не шлём
  const { id, method, params } = msg;
  if (id === undefined || id === null) return;             // уведомление: ответа не бывает
  if (typeof method !== 'string') return replyError(id, -32600, 'Invalid Request');
  switch (method) {
    case 'initialize': {
      const asked = params?.protocolVersion;
      const protocolVersion = VERSIONS.includes(asked) ? asked : VERSIONS[VERSIONS.length - 1];
      log(`Клиент: ${params?.clientInfo?.name || '?'} ${params?.clientInfo?.version || ''}, протокол ${asked} → ${protocolVersion}`);
      return reply(id, { protocolVersion, capabilities: { tools: { listChanged: false } }, serverInfo: SERVER_INFO, instructions: INSTRUCTIONS });
    }
    case 'ping':
      return reply(id, {});
    case 'tools/list':
      return reply(id, { tools: TOOLS });
    case 'tools/call': {
      const name = params?.name, args = params?.arguments || {};
      if (!TOOLS.some(t => t.name === name)) return replyError(id, -32602, 'Нет такого инструмента: ' + String(name));
      try {
        const t = await ship();
        const text = await t.run(name, args);
        return reply(id, { content: [{ type: 'text', text }], isError: false });
      } catch (e) {
        const err = e as RayError;
        log(`${name}: ${err.message}`);
        return reply(id, { content: [{ type: 'text', text: `Ошибка${err.code ? ' [' + err.code + ']' : ''}: ${err.message}` }], isError: true });
      }
    }
    default:
      return replyError(id, -32601, 'Method not found: ' + method);
  }
}

let buf = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', (chunk: string) => {
  buf += chunk;
  let nl: number;
  while ((nl = buf.indexOf('\n')) >= 0) {
    const line = buf.slice(0, nl).trim();
    buf = buf.slice(nl + 1);
    if (!line) continue;
    let msg: unknown;
    try { msg = JSON.parse(line); } catch { replyError(null, -32700, 'Parse error'); continue; }
    // вызовы не ждут друг друга: wait может длиться минуты, а ping — нет
    handle(msg).catch(e => log('сбой: ' + String(e)));
  }
});
process.stdin.on('end', () => {
  log('stdin закрыт — выхожу');
  const done = () => process.exit(0);
  if (client) client.close().then(done, done); else done();
});
log(`Готов: ${URL}, пилот ${PILOT || '(первый в аккаунте)'}`);
