"""Проверка клиента WebSocket (python/ray_mcp/ws.py) против маленького сервера на asyncio — без сети и без игры.

    npm test -- ws          (только через tests/run.mjs: он пишет прогон в статистику)
"""
from __future__ import annotations

# @category fast
import os as _os
if _os.environ.get('DEVSTAT_RUN') != 'tests':   # tests/run.mjs ставит; мимо него проверка не идёт
    raise RuntimeError('проверки запускаются только через npm test [-- ws] (tests/run.mjs) — каждый прогон пишется в статистику')

import asyncio
import base64
import os
import socket
import struct
import sys
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / 'python'))

from ray_mcp.ws import WebSocket, HandshakeError, ConnectionClosed, accept_key, mask_bytes  # noqa: E402

TEXT, BINARY, CONT, CLOSE, PING, PONG = 0x1, 0x2, 0x0, 0x8, 0x9, 0xA


class Peer:
    """Серверная сторона одного соединения: читает кадры клиента, шлёт свои."""

    def __init__(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter):
        self.reader, self.writer = reader, writer

    async def frame(self, timeout: float = 3.0) -> dict:
        async def read():
            b0, b1 = await self.reader.readexactly(2)
            n = b1 & 0x7F
            form = n
            if n == 126:
                n = struct.unpack('!H', await self.reader.readexactly(2))[0]
            elif n == 127:
                n = struct.unpack('!Q', await self.reader.readexactly(8))[0]
            masked = bool(b1 & 0x80)
            mask = await self.reader.readexactly(4) if masked else b''
            data = await self.reader.readexactly(n) if n else b''
            if masked:
                data = mask_bytes(data, mask)
            return {'fin': bool(b0 & 0x80), 'op': b0 & 0x0F, 'masked': masked, 'len_form': form, 'data': data}
        return await asyncio.wait_for(read(), timeout)

    def raw(self, op: int, data: bytes, fin: bool = True, mask: bool = False) -> bytes:
        n = len(data)
        head = bytearray([(0x80 if fin else 0) | op])
        m = 0x80 if mask else 0
        if n < 126:
            head.append(m | n)
        elif n < 65536:
            head.append(m | 126)
            head += struct.pack('!H', n)
        else:
            head.append(m | 127)
            head += struct.pack('!Q', n)
        if mask:
            key = os.urandom(4)
            return bytes(head) + key + mask_bytes(data, key)
        return bytes(head) + data

    async def send(self, op: int, data: bytes, fin: bool = True, mask: bool = False) -> None:
        self.writer.write(self.raw(op, data, fin, mask))
        await self.writer.drain()

    async def close_frame(self, code: int, reason: str = '') -> None:
        await self.send(CLOSE, struct.pack('!H', code) + reason.encode('utf-8'))


class Server:
    """Сервер WebSocket на свободном порту. mode: ok | bad_accept | not101."""

    def __init__(self, mode: str = 'ok'):
        self.mode = mode
        self.peers: asyncio.Queue = asyncio.Queue()
        self.writers: list[asyncio.StreamWriter] = []
        self.request: tuple[str, dict] | None = None

    async def start(self) -> 'Server':
        self.server = await asyncio.start_server(self.handle, '127.0.0.1', 0)
        self.port = self.server.sockets[0].getsockname()[1]
        return self

    async def handle(self, reader, writer):
        self.writers.append(writer)
        head = await reader.readuntil(b'\r\n\r\n')
        lines = head.decode('latin-1').split('\r\n')
        hdr = {k.strip().lower(): v.strip() for k, v in (l.split(':', 1) for l in lines[1:] if ':' in l)}
        self.request = (lines[0], hdr)
        if self.mode == 'not101':
            writer.write(b'HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n')
            await writer.drain()
            writer.close()
            return
        accept = 'AAAAAAAAAAAAAAAAAAAAAAAAAAA=' if self.mode == 'bad_accept' else accept_key(hdr['sec-websocket-key'])
        writer.write(('HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n'
                      f'Sec-WebSocket-Accept: {accept}\r\n\r\n').encode('latin-1'))
        await writer.drain()
        await self.peers.put(Peer(reader, writer))

    async def peer(self) -> Peer:
        return await asyncio.wait_for(self.peers.get(), 3)

    def url(self, path: str = '/ws') -> str:
        return f'ws://127.0.0.1:{self.port}{path}'

    async def stop(self) -> None:
        for w in self.writers:
            w.close()
        self.server.close()
        await self.server.wait_closed()


class Helpers(unittest.TestCase):
    def test_accept_key_rfc_example(self):
        # пример из RFC 6455, раздел 1.3
        self.assertEqual(accept_key('dGhlIHNhbXBsZSBub25jZQ=='), 's3pPLMBiTxaQ9kYGzzhZRbK+xOo=')

    def test_mask_roundtrip(self):
        data = os.urandom(1001)
        key = b'\x01\x02\x03\x04'
        self.assertNotEqual(mask_bytes(data, key), data)
        self.assertEqual(mask_bytes(mask_bytes(data, key), key), data)
        self.assertEqual(mask_bytes(b'\x00\x00\x00\x00\x00', key), b'\x01\x02\x03\x04\x01')


class Protocol(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.srv = await Server().start()

    async def asyncTearDown(self):
        await self.srv.stop()

    async def test_handshake_and_echo_all_length_forms(self):
        ws = await WebSocket.connect(self.srv.url('/ws?x=1'), max_frame=1 << 20)
        peer = await self.srv.peer()
        line, hdr = self.srv.request
        self.assertEqual(line, 'GET /ws?x=1 HTTP/1.1')
        self.assertEqual(hdr['upgrade'].lower(), 'websocket')
        self.assertEqual(hdr['sec-websocket-version'], '13')
        self.assertEqual(hdr['host'], f'127.0.0.1:{self.srv.port}')
        self.assertEqual(len(base64.b64decode(hdr['sec-websocket-key'])), 16)
        for n, form in ((5, 5), (300, 126), (70_000, 127)):   # длина 7 бит, 16 бит и 64 бита
            text = 'ж' * (n // 2) + 'x' * (n % 2)             # n байт UTF-8: кириллица — по два байта на букву
            await ws.send(text)
            f = await peer.frame()
            self.assertTrue(f['masked'], 'кадры клиента маскированы')
            self.assertTrue(f['fin'])
            self.assertEqual((f['op'], f['len_form'], len(f['data'])), (TEXT, form, n))
            self.assertEqual(f['data'].decode('utf-8'), text)
            await peer.send(TEXT, f['data'])
            self.assertEqual(await asyncio.wait_for(ws.recv(), 3), text)
        await ws.send(b'\x00\xff')
        f = await peer.frame()
        self.assertEqual((f['op'], f['data']), (BINARY, b'\x00\xff'))
        await peer.send(BINARY, b'\x01\x02')
        self.assertEqual(await ws.recv(), b'\x01\x02')
        await ws.close(timeout=0.5)

    async def test_server_fragments_with_ping_in_between(self):
        ws = await WebSocket.connect(self.srv.url())
        peer = await self.srv.peer()
        data = 'Привет, пилот!'.encode('utf-8')
        await peer.send(TEXT, data[:3], fin=False)          # разрез посреди буквы
        await peer.send(PING, b'tick')
        await peer.send(CONT, data[3:9], fin=False)
        await peer.send(CONT, data[9:], fin=True)
        self.assertEqual(await asyncio.wait_for(ws.recv(), 3), 'Привет, пилот!')
        pong = await peer.frame()
        self.assertEqual((pong['op'], pong['data'], pong['masked']), (PONG, b'tick', True))
        await ws.close(timeout=0.5)

    async def test_client_fragments_long_messages(self):
        ws = await WebSocket.connect(self.srv.url(), max_frame=10)
        peer = await self.srv.peer()
        await ws.send('a' * 25)
        frames = [await peer.frame() for _ in range(3)]
        self.assertEqual([(f['op'], f['fin'], len(f['data'])) for f in frames], [(TEXT, False, 10), (CONT, False, 10), (CONT, True, 5)])
        self.assertTrue(all(f['masked'] for f in frames))
        await ws.close(timeout=0.5)

    async def test_client_ping_gets_pong(self):
        ws = await WebSocket.connect(self.srv.url())
        peer = await self.srv.peer()
        await ws.ping(b'hi')
        f = await peer.frame()
        self.assertEqual((f['op'], f['data']), (PING, b'hi'))
        await peer.send(PONG, b'hi')
        for _ in range(100):
            if ws.last_pong:
                break
            await asyncio.sleep(0.01)
        self.assertGreater(ws.last_pong, 0)
        await ws.close(timeout=0.5)

    async def test_server_closes_with_4001(self):
        ws = await WebSocket.connect(self.srv.url())
        peer = await self.srv.peer()
        await peer.close_frame(4001, 'Пилот открыт в другом месте')
        with self.assertRaises(ConnectionClosed) as cm:
            await asyncio.wait_for(ws.recv(), 3)
        self.assertEqual(cm.exception.code, 4001)
        self.assertEqual(cm.exception.reason, 'Пилот открыт в другом месте')
        echo = await peer.frame()
        self.assertEqual(echo['op'], CLOSE)
        self.assertEqual(struct.unpack('!H', echo['data'][:2])[0], 4001)
        self.assertTrue(ws.closed)
        with self.assertRaises(ConnectionClosed):
            await ws.send('после закрытия')

    async def test_client_closes_cleanly(self):
        ws = await WebSocket.connect(self.srv.url())
        peer = await self.srv.peer()
        task = asyncio.create_task(ws.close(1000, 'bye'))
        f = await peer.frame()
        self.assertEqual(f['op'], CLOSE)
        self.assertEqual(struct.unpack('!H', f['data'][:2])[0], 1000)
        self.assertEqual(f['data'][2:], b'bye')
        t0 = time.monotonic()
        await peer.close_frame(1000)
        await asyncio.wait_for(task, 3)
        self.assertLess(time.monotonic() - t0, 1.0, 'закрылся сразу по ответному CLOSE')
        self.assertTrue(ws.closed)
        self.assertEqual(ws.close_code, 1000)

    async def test_masked_server_frame_is_protocol_error(self):
        ws = await WebSocket.connect(self.srv.url())
        peer = await self.srv.peer()
        await peer.send(TEXT, b'nope', mask=True)
        with self.assertRaises(ConnectionClosed) as cm:
            await asyncio.wait_for(ws.recv(), 3)
        self.assertEqual(cm.exception.code, 1002)
        f = await peer.frame()
        self.assertEqual((f['op'], struct.unpack('!H', f['data'][:2])[0]), (CLOSE, 1002))

    async def test_invalid_utf8_text_is_1007(self):
        ws = await WebSocket.connect(self.srv.url())
        peer = await self.srv.peer()
        await peer.send(TEXT, b'\xff\xfe')
        with self.assertRaises(ConnectionClosed) as cm:
            await asyncio.wait_for(ws.recv(), 3)
        self.assertEqual(cm.exception.code, 1007)

    async def test_too_big_message_is_1009(self):
        ws = await WebSocket.connect(self.srv.url(), max_size=100)
        peer = await self.srv.peer()
        await peer.send(BINARY, b'x' * 101)
        with self.assertRaises(ConnectionClosed) as cm:
            await asyncio.wait_for(ws.recv(), 3)
        self.assertEqual(cm.exception.code, 1009)


class Handshake(unittest.IsolatedAsyncioTestCase):
    async def test_bad_accept(self):
        srv = await Server('bad_accept').start()
        try:
            with self.assertRaises(HandshakeError) as cm:
                await WebSocket.connect(srv.url())
            self.assertIn('Sec-WebSocket-Accept', str(cm.exception))
        finally:
            await srv.stop()

    async def test_not_101(self):
        srv = await Server('not101').start()
        try:
            with self.assertRaises(HandshakeError) as cm:
                await WebSocket.connect(srv.url())
            self.assertIn('404', str(cm.exception))
        finally:
            await srv.stop()

    async def test_connection_refused(self):
        s = socket.socket()
        s.bind(('127.0.0.1', 0))
        port = s.getsockname()[1]
        s.close()
        with self.assertRaises(ConnectionClosed) as cm:
            await WebSocket.connect(f'ws://127.0.0.1:{port}/ws', timeout=3)
        self.assertEqual(cm.exception.code, 1006)

    async def test_bad_url(self):
        with self.assertRaises(ValueError):
            await WebSocket.connect('http://127.0.0.1/ws')


if __name__ == '__main__':
    unittest.main()
