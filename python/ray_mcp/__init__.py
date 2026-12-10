"""ray_mcp — клиент протокола игры «Луч» (проект Ray) для ботов и ИИ-агентов. Только стандартная библиотека Python 3.11+."""
from .client import RayClient, RemoteObject, RayError, Pkt, Nav, NAV_NAMES, Err, DEFAULT_URL, env, dist, surface
from .ws import WebSocket, WebSocketError, HandshakeError, ConnectionClosed

__all__ = ['RayClient', 'RemoteObject', 'RayError', 'Pkt', 'Nav', 'NAV_NAMES', 'Err', 'DEFAULT_URL', 'env', 'dist', 'surface',
           'WebSocket', 'WebSocketError', 'HandshakeError', 'ConnectionClosed']
__version__ = '0.1.0'
