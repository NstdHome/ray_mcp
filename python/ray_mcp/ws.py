"""Клиент WebSocket (RFC 6455) на asyncio — только стандартная библиотека.

Умеет: рукопожатие с проверкой Sec-WebSocket-Accept, текстовые и двоичные сообщения (кадры клиента маскируются),
фрагментацию в обе стороны, ответ PONG на PING, закрытие по правилам, ws:// и wss:// (через ssl).
Не умеет и не просит: расширения (permessage-deflate) и подпротоколы — игре они не нужны.

    ws = await WebSocket.connect('ws://localhost:8773/ws')
    await ws.send('[7, 1]')
    text = await ws.recv()          # ConnectionClosed, когда соединение закрыто
    await ws.close()
"""
from __future__ import annotations

import asyncio
import base64
import hashlib
import os
import ssl as ssl_module
import struct
from urllib.parse import urlsplit

GUID = '258EAFA5-E914-47DA-95CA-C5AB0DC85B11'
OP_CONT, OP_TEXT, OP_BINARY, OP_CLOSE, OP_PING, OP_PONG = 0x0, 0x1, 0x2, 0x8, 0x9, 0xA

__all__ = ['WebSocket', 'WebSocketError', 'HandshakeError', 'ConnectionClosed', 'accept_key', 'mask_bytes']


class WebSocketError(Exception):
    """Ошибка WebSocket."""


class HandshakeError(WebSocketError):
    """Сервер не перешёл на WebSocket или ответил не по правилам."""


class ConnectionClosed(WebSocketError):
    """Соединение закрыто: code — код закрытия (1000 — штатно, 1006 — оборвалось без кадра закрытия)."""

    def __init__(self, code: int = 1006, reason: str = ''):
        super().__init__(f'соединение закрыто: {code} {reason}'.strip())
        self.code = code
        self.reason = reason


class _ProtocolError(Exception):
    def __init__(self, code: int, reason: str):
        super().__init__(reason)
        self.code = code
        self.reason = reason


_CLOSED = object()


def accept_key(key: str) -> str:
    """Ответ сервера на Sec-WebSocket-Key (RFC 6455, 4.2.2)."""
    return base64.b64encode(hashlib.sha1((key + GUID).encode('ascii')).digest()).decode('ascii')


def mask_bytes(data: bytes, mask: bytes) -> bytes:
    """XOR с 4-байтовой маской (одним большим целым — быстро и на больших сообщениях)."""
    n = len(data)
    if not n:
        return b''
    m = int.from_bytes((mask * (n // 4 + 1))[:n], 'big')
    return (int.from_bytes(data, 'big') ^ m).to_bytes(n, 'big')


class WebSocket:
    """Соединение WebSocket со стороны клиента."""

    def __init__(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter, *,
                 max_size: int = 16 << 20, max_frame: int = 1 << 16):
        self._reader = reader
        self._writer = writer
        self.max_size = max_size      # самое большое сообщение, которое примем
        self.max_frame = max_frame    # сообщения длиннее уходят фрагментами такой длины
        self.closed = False
        self.close_code: int | None = None
        self.close_reason = ''
        self.last_pong = 0.0
        self._close_sent = False
        self._queue: asyncio.Queue = asyncio.Queue()
        self._lock = asyncio.Lock()
        self._done = asyncio.Event()
        self._task = asyncio.get_running_loop().create_task(self._read_loop())

    # ---------------- соединение ----------------
    @classmethod
    async def connect(cls, url: str, *, timeout: float = 10.0, ssl: ssl_module.SSLContext | None = None,
                      headers: dict[str, str] | None = None, max_size: int = 16 << 20,
                      max_frame: int = 1 << 16) -> 'WebSocket':
        """Открыть соединение: TCP (или TLS для wss://), затем рукопожатие HTTP/1.1 Upgrade."""
        u = urlsplit(url)
        if u.scheme not in ('ws', 'wss') or not u.hostname:
            raise ValueError(f'нужен адрес ws:// или wss://, а не {url!r}')
        secure = u.scheme == 'wss'
        host = u.hostname
        port = u.port or (443 if secure else 80)
        path = (u.path or '/') + ('?' + u.query if u.query else '')
        ctx = (ssl or ssl_module.create_default_context()) if secure else None
        try:
            reader, writer = await asyncio.wait_for(
                asyncio.open_connection(host, port, ssl=ctx, server_hostname=host if secure else None), timeout)
        except (OSError, asyncio.TimeoutError) as e:
            raise ConnectionClosed(1006, f'нет связи с {host}:{port}: {e}') from e

        key = base64.b64encode(os.urandom(16)).decode('ascii')
        host_header = f'[{host}]' if ':' in host else host
        if u.port:
            host_header += f':{u.port}'
        lines = [f'GET {path} HTTP/1.1', f'Host: {host_header}', 'Upgrade: websocket', 'Connection: Upgrade',
                 f'Sec-WebSocket-Key: {key}', 'Sec-WebSocket-Version: 13']
        lines += [f'{k}: {v}' for k, v in (headers or {}).items()]
        writer.write(('\r\n'.join(lines) + '\r\n\r\n').encode('latin-1'))
        try:
            await writer.drain()
            head = await asyncio.wait_for(reader.readuntil(b'\r\n\r\n'), timeout)
        except (OSError, asyncio.TimeoutError, asyncio.IncompleteReadError, asyncio.LimitOverrunError) as e:
            writer.close()
            raise HandshakeError(f'сервер не ответил на рукопожатие: {e!r}') from e

        status, *rest = head.decode('latin-1').split('\r\n')
        parts = status.split(' ', 2)
        got = {}
        for line in rest:
            if ':' in line:
                k, v = line.split(':', 1)
                got[k.strip().lower()] = v.strip()
        problem = None
        if len(parts) < 2 or parts[1] != '101':
            problem = f'сервер не перешёл на WebSocket: {status}'
        elif got.get('upgrade', '').lower() != 'websocket' or 'upgrade' not in got.get('connection', '').lower():
            problem = 'в ответе нет Upgrade: websocket'
        elif got.get('sec-websocket-accept') != accept_key(key):
            problem = 'неверный Sec-WebSocket-Accept'
        if problem:
            writer.close()
            raise HandshakeError(problem)
        return cls(reader, writer, max_size=max_size, max_frame=max_frame)

    # ---------------- отправка ----------------
    def _frame(self, op: int, data: bytes, fin: bool = True) -> bytes:
        n = len(data)
        head = bytearray([(0x80 if fin else 0) | op])
        if n < 126:
            head.append(0x80 | n)
        elif n < 65536:
            head.append(0x80 | 126)
            head += struct.pack('!H', n)
        else:
            head.append(0x80 | 127)
            head += struct.pack('!Q', n)
        mask = os.urandom(4)
        return bytes(head) + mask + mask_bytes(data, mask)

    async def _send_frames(self, frames: list[bytes]) -> None:
        async with self._lock:
            for f in frames:
                self._writer.write(f)
            await self._writer.drain()

    async def send(self, message: str | bytes) -> None:
        """Отправить сообщение: str — текстом, bytes — двоичным; длинное — фрагментами по max_frame байт."""
        if self.closed or self._close_sent:
            raise ConnectionClosed(self.close_code or 1006, self.close_reason)
        if isinstance(message, str):
            op, data = OP_TEXT, message.encode('utf-8')
        else:
            op, data = OP_BINARY, bytes(message)
        step = max(1, self.max_frame)
        if len(data) <= step:
            frames = [self._frame(op, data)]
        else:
            chunks = [data[i:i + step] for i in range(0, len(data), step)]
            frames = [self._frame(op if i == 0 else OP_CONT, c, fin=i == len(chunks) - 1) for i, c in enumerate(chunks)]
        try:
            await self._send_frames(frames)
        except (OSError, RuntimeError) as e:
            raise ConnectionClosed(1006, str(e)) from e

    async def ping(self, data: bytes = b'') -> None:
        """Кадр PING (сервер ответит PONG; время ответа — в last_pong)."""
        await self._send_frames([self._frame(OP_PING, data[:125])])

    # ---------------- приём ----------------
    async def recv(self) -> str | bytes:
        """Следующее сообщение: str для текстовых, bytes для двоичных. Закрыто — ConnectionClosed."""
        item = await self._queue.get()
        if item is _CLOSED:
            self._queue.put_nowait(_CLOSED)
            raise ConnectionClosed(self.close_code or 1006, self.close_reason)
        return item

    def __aiter__(self):
        return self

    async def __anext__(self):
        try:
            return await self.recv()
        except ConnectionClosed:
            raise StopAsyncIteration

    async def _read_loop(self) -> None:
        r = self._reader
        frags: list[bytes] = []
        frag_op: int | None = None
        size = 0
        try:
            while True:
                b0, b1 = await r.readexactly(2)
                fin, op = bool(b0 & 0x80), b0 & 0x0F
                if b0 & 0x70:
                    raise _ProtocolError(1002, 'расширения не согласованы (RSV)')
                n = b1 & 0x7F
                if n == 126:
                    n = struct.unpack('!H', await r.readexactly(2))[0]
                elif n == 127:
                    n = struct.unpack('!Q', await r.readexactly(8))[0]
                if b1 & 0x80:
                    raise _ProtocolError(1002, 'сервер прислал маскированный кадр')
                if n > self.max_size:
                    raise _ProtocolError(1009, 'слишком большое сообщение')
                data = await r.readexactly(n) if n else b''
                if op >= 0x8:   # управляющие кадры: не длиннее 125 байт и не фрагментами
                    if not fin or n > 125:
                        raise _ProtocolError(1002, 'плохой управляющий кадр')
                    if op == OP_CLOSE:
                        self.close_code = struct.unpack('!H', data[:2])[0] if n >= 2 else 1005
                        self.close_reason = data[2:].decode('utf-8', 'replace')
                        if not self._close_sent:   # ответить тем же кодом
                            self._close_sent = True
                            try:
                                await self._send_frames([self._frame(OP_CLOSE, data[:2])])
                            except (OSError, RuntimeError):
                                pass
                        return
                    if op == OP_PING:
                        if not self._close_sent:
                            await self._send_frames([self._frame(OP_PONG, data)])
                    elif op == OP_PONG:
                        self.last_pong = asyncio.get_running_loop().time()
                    else:
                        raise _ProtocolError(1002, f'неизвестный управляющий кадр {op}')
                    continue
                if op == OP_CONT:
                    if frag_op is None:
                        raise _ProtocolError(1002, 'продолжение без начала')
                elif op in (OP_TEXT, OP_BINARY):
                    if frag_op is not None:
                        raise _ProtocolError(1002, 'новое сообщение посреди фрагментов')
                    frag_op = op
                else:
                    raise _ProtocolError(1002, f'неизвестный кадр {op}')
                frags.append(data)
                size += n
                if size > self.max_size:
                    raise _ProtocolError(1009, 'слишком большое сообщение')
                if fin:
                    msg = frags[0] if len(frags) == 1 else b''.join(frags)
                    if frag_op == OP_TEXT:
                        try:
                            self._queue.put_nowait(msg.decode('utf-8'))
                        except UnicodeDecodeError:
                            raise _ProtocolError(1007, 'текст не в UTF-8')
                    else:
                        self._queue.put_nowait(msg)
                    frags, frag_op, size = [], None, 0
        except _ProtocolError as e:
            self.close_code, self.close_reason = e.code, e.reason
            if not self._close_sent:
                self._close_sent = True
                try:
                    await self._send_frames([self._frame(OP_CLOSE, struct.pack('!H', e.code) + e.reason.encode('utf-8')[:120])])
                except (OSError, RuntimeError):
                    pass
        except (asyncio.IncompleteReadError, OSError, asyncio.CancelledError):
            if self.close_code is None:
                self.close_code = 1006
        finally:
            self.closed = True
            self._queue.put_nowait(_CLOSED)
            try:
                self._writer.close()
            except (OSError, RuntimeError):
                pass
            self._done.set()

    # ---------------- закрытие ----------------
    async def close(self, code: int = 1000, reason: str = '', timeout: float = 3.0) -> None:
        """Закрыть по правилам: кадр CLOSE, ждать ответного (не дольше timeout), затем закрыть сокет."""
        if not self.closed and not self._close_sent:
            self._close_sent = True
            try:
                await self._send_frames([self._frame(OP_CLOSE, struct.pack('!H', code) + reason.encode('utf-8')[:120])])
            except (OSError, RuntimeError):
                pass
        try:
            await asyncio.wait_for(self._done.wait(), timeout)
        except asyncio.TimeoutError:
            self._task.cancel()
            try:
                self._writer.close()
            except (OSError, RuntimeError):
                pass
            await asyncio.sleep(0)

    async def wait_closed(self) -> None:
        """Дождаться закрытия соединения (с любой стороны)."""
        await self._done.wait()
