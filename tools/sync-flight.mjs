// The flight core — copies of the game's own files (eva/game/shared): the client here flies every ship it knows with the
// server's substeps and gets the server's doubles bit for bit, so the copies must be the game's files exactly.
//
//   node tools/sync-flight.mjs            copy them from the game (RAY_GAME, or the game around this folder)
//   node tools/sync-flight.mjs --check    only say whether they are the same (exit 1 when not)
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const FLIGHT_FILES = ['detmath.js', 'motion.js', 'mirror.js'];
const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
export const FLIGHT_DIR = path.join(ROOT, 'ts', 'flight');

/** The game's eva/game folder: RAY_GAME, else this module inside the game's repository (ray/ray_mcp), else ../ray next to it. */
export function findGame() {
  const tries = [process.env.RAY_GAME, path.join(ROOT, '..', 'eva', 'game'), path.join(ROOT, '..', 'ray', 'eva', 'game')].filter(Boolean);
  return tries.map(d => path.resolve(d)).find(d => fs.existsSync(path.join(d, 'shared', 'motion.js'))) || null;
}

/** The files that differ from the game's: [] when all are the same (line ends aside: a Windows checkout may have CRLF). */
export function flightDiff(game = findGame()) {
  if (!game) return null;
  const text = p => fs.readFileSync(p, 'utf8').replace(/\r\n/g, '\n');
  return FLIGHT_FILES.filter(f => {
    const a = path.join(game, 'shared', f), b = path.join(FLIGHT_DIR, f);
    return !fs.existsSync(b) || text(a) !== text(b);
  });
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const game = findGame();
  if (!game) { console.log('Нет копии игры: задайте RAY_GAME=…/eva/game'); process.exit(2); }
  const diff = flightDiff(game);
  if (process.argv.includes('--check')) {
    console.log(diff.length ? 'Отличаются от игры: ' + diff.join(', ') + ' — node tools/sync-flight.mjs' : 'Ядро полёта — как в игре');
    process.exit(diff.length ? 1 : 0);
  }
  fs.mkdirSync(FLIGHT_DIR, { recursive: true });
  for (const f of FLIGHT_FILES) fs.copyFileSync(path.join(game, 'shared', f), path.join(FLIGHT_DIR, f));
  console.log(`Скопировано из ${game}: ${FLIGHT_FILES.join(', ')}${diff.length ? ' (менялись: ' + diff.join(', ') + ')' : ' (без изменений)'}`);
}
