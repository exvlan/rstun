#!/usr/bin/env python3
"""Minimal TURN (RFC 8656) probe: standard library only.

Why a second probe next to `rstun-interop-probe.py`: the STUN probe asserts
Binding behaviour; TURN needs a *stateful* client (challenge → Allocate →
CreatePermission → Send/Data → ChannelBind → Refresh) before anything can be
said about relayed bytes. This one does exactly that and prints one canonical
line per step, so the same script can be run against this server and against
coturn and the two outputs diffed:

    python3 script/lab/rstun-turn-probe.py lifecycle --server 127.0.0.1:34980
    python3 script/lab/rstun-turn-probe.py relay     --server 127.0.0.1:34980
    python3 script/lab/rstun-turn-probe.py relay     --server '[::1]:34980' --family inet6
    python3 script/lab/rstun-turn-probe.py auth      --server 127.0.0.1:34980 \
        --nonce-lifetime 1
    python3 script/lab/rstun-turn-probe.py tcp-relay --server 127.0.0.1:34980

`tcp-relay` is the RFC 6062 **outbound** flow over a TCP control connection:
`Allocate(REQUESTED-TRANSPORT=6)` → `Connect` → `ConnectionBind` → raw bytes.
It runs identically against coturn (same `--server`/credentials). `tcp-relay-passive`
is the **inbound** half (§5.3): a peer dials the relayed transport address, the
server sends a `ConnectionAttempt` on the control connection and the client binds
it on a new connection. Together the two probe flows cover both RFC 6062 halves.
coturn 4.6.1's `turnutils_uclient -T/-P` is not an oracle here: on a cross-source-
port `ConnectionBind` it reuses the control nonce, gets `401` (rstun binds
nonces to the source IP:port per RFC 8489), does not retry and hangs/floods logs
(`connection bind error 0` → `client_write: Uninitialized atc`).

`--family inet6` moves the client and the peer to `::1` and asserts that
`XOR-RELAYED-ADDRESS` names an IPv6 address (the IPv6 relay path that used to
have no regression at all). The `loopback` / `permission-limit` modes keep
their hard-coded IPv4 peers and are only meaningful with the default family.

Exit code: 0 = every assertion passed; 1 = assertion failed; 2 = usage;
77 = environment/tool problem (the shell wrapper turns that into SKIP).

Output is deliberately stable: transaction ids, nonces and ports are never
printed, so `diff` between two servers is meaningful.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import hmac
import os
import socket
import ssl
import struct
import sys
import time

MAGIC_COOKIE = 0x2112A442
HEADER_LEN = 20

METHOD_ALLOCATE = 0x003
METHOD_REFRESH = 0x004
METHOD_SEND = 0x006
METHOD_DATA = 0x007
METHOD_CREATE_PERMISSION = 0x008
METHOD_CHANNEL_BIND = 0x009
METHOD_CONNECT = 0x00A
METHOD_CONNECTION_BIND = 0x00B
METHOD_CONNECTION_ATTEMPT = 0x00C

CLASS_REQUEST = 0
CLASS_INDICATION = 1
CLASS_SUCCESS = 2
CLASS_ERROR = 3

ATTR_CHANNEL_NUMBER = 0x000C
ATTR_LIFETIME = 0x000D
ATTR_XOR_PEER_ADDRESS = 0x0012
ATTR_DATA = 0x0013
ATTR_XOR_RELAYED_ADDRESS = 0x0016
ATTR_EVEN_PORT = 0x0018
ATTR_REQUESTED_TRANSPORT = 0x0019
ATTR_DONT_FRAGMENT = 0x001A
ATTR_USERNAME = 0x0006
ATTR_MESSAGE_INTEGRITY = 0x0008
ATTR_ERROR_CODE = 0x0009
ATTR_CHANGE_REQUEST = 0x0003
ATTR_RESPONSE_ORIGIN = 0x802B
ATTR_OTHER_ADDRESS = 0x802C
ATTR_REALM = 0x0014
ATTR_NONCE = 0x0015
ATTR_XOR_MAPPED_ADDRESS = 0x0020
ATTR_CONNECTION_ID = 0x002A
ATTR_SOFTWARE = 0x8022

TRANSPORT_UDP = 17
TRANSPORT_TCP = 6
CHANNEL = 0x4000


class Probe:
    def __init__(self, args: argparse.Namespace) -> None:
        self.server = (args.host, args.port)
        self.user = args.user
        self.password = args.password
        self.realm = args.realm
        self.default_lifetime = args.default_lifetime
        self.strict_refresh = not args.lenient_refresh
        self.key = hashlib.md5(
            f"{self.user}:{self.realm}:{self.password}".encode()
        ).digest()
        self.timeout = args.timeout
        # `--family inet6`: client, peer and the relay all live on ::1. The
        # XOR addresses have to be encoded/decoded per family, so this is a
        # probe-wide setting, not a per-call one.
        self.family = args.family
        self.af = socket.AF_INET6 if args.family == "inet6" else socket.AF_INET
        self.bind = ("::1", 0) if self.af == socket.AF_INET6 else ("127.0.0.1", 0)
        self.show_relay = args.show_relay
        self.socket = socket.socket(self.af, socket.SOCK_DGRAM)
        self.socket.settimeout(args.timeout)
        self.connected = False
        self.prefix = ""
        self.nonce = ""
        self.sequence = 0
        self.failures = 0

    # -- wire ------------------------------------------------------------

    def _transaction(self) -> bytes:
        self.sequence += 1
        return struct.pack("!QI", int(time.time() * 1000) & 0xFFFFFFFF, self.sequence)[-12:]

    @staticmethod
    def _message_type(method: int, klass: int) -> int:
        return (
            (method & 0x000F)
            | ((method & 0x0070) << 1)
            | ((method & 0x0F80) << 2)
            | ((klass & 0b10) << 7)
            | ((klass & 0b01) << 4)
        )

    @staticmethod
    def _attribute(attr_type: int, value: bytes) -> bytes:
        padded = value + b"\0" * ((4 - len(value) % 4) % 4)
        return struct.pack("!HH", attr_type, len(value)) + padded

    def _encode(
        self, method: int, klass: int, transaction: bytes, attributes: list[bytes]
    ) -> bytes:
        body = b"".join(attributes)
        return (
            struct.pack("!HH", self._message_type(method, klass), len(body))
            + struct.pack("!I", MAGIC_COOKIE)
            + transaction
            + body
        )

    def _seal(self, frame: bytes) -> bytes:
        adjusted = len(frame) - HEADER_LEN + 24
        prefix = frame[:2] + struct.pack("!H", adjusted) + frame[4:]
        mac = hmac.new(self.key, prefix, hashlib.sha1).digest()
        return prefix + struct.pack("!HH", ATTR_MESSAGE_INTEGRITY, 20) + mac

    def _xor_address(self, address: tuple[str, int], transaction: bytes) -> bytes:
        mask = struct.pack("!I", MAGIC_COOKIE) + transaction
        if self.af == socket.AF_INET6:
            ip = socket.inet_pton(socket.AF_INET6, address[0])
            return (
                b"\0\x02"
                + struct.pack("!H", address[1] ^ (MAGIC_COOKIE >> 16))
                + bytes(a ^ b for a, b in zip(ip, mask))
            )
        ip = socket.inet_aton(address[0])
        return (
            b"\0\x01"
            + struct.pack("!H", address[1] ^ (MAGIC_COOKIE >> 16))
            + bytes(a ^ b for a, b in zip(ip, mask))
        )

    @staticmethod
    def _decode_xor_address(value: bytes, transaction: bytes) -> tuple[str, int]:
        family = value[1]
        port = struct.unpack("!H", value[2:4])[0] ^ (MAGIC_COOKIE >> 16)
        mask = struct.pack("!I", MAGIC_COOKIE) + transaction
        if family == 0x01:
            ip = bytes(a ^ b for a, b in zip(value[4:8], mask))
            return socket.inet_ntoa(ip), port
        if family == 0x02:
            ip = bytes(a ^ b for a, b in zip(value[4:20], mask))
            return socket.inet_ntop(socket.AF_INET6, ip), port
        raise ValueError(f"unknown XOR address family {family:#04x}")

    def build_request(
        self,
        method: int,
        transaction: bytes,
        attributes: list[bytes],
        *,
        authenticate: bool,
        nonce: str | None = None,
    ) -> bytes:
        if authenticate:
            attributes = attributes + [
                self._attribute(ATTR_USERNAME, self.user.encode()),
                self._attribute(ATTR_REALM, self.realm.encode()),
                self._attribute(
                    ATTR_NONCE, (self.nonce if nonce is None else nonce).encode()
                ),
            ]
        frame = self._encode(method, CLASS_REQUEST, transaction, attributes)
        return self._seal(frame) if authenticate else frame

    def _send(self, frame: bytes) -> None:
        if self.connected:
            self.socket.send(frame)
        else:
            self.socket.sendto(frame, self.server)

    def exchange(self, frame: bytes) -> bytes:
        self._send(frame)
        reply, _ = self.socket.recvfrom(65535)
        return reply

    def request(
        self,
        method: int,
        attributes: list[bytes],
        *,
        authenticate: bool,
    ) -> tuple[int, list[tuple[int, bytes]], bytes]:
        transaction = self._transaction()
        frame = self.build_request(method, transaction, attributes, authenticate=authenticate)
        reply = self.exchange(frame)
        return self._parse(reply, transaction)

    def reconnect(self) -> None:
        """New source port = new TURN 5-tuple (per-case isolation)."""
        self.socket.close()
        self.socket = socket.socket(self.af, socket.SOCK_DGRAM)
        self.socket.settimeout(self.timeout)
        self.nonce = ""

    def set_identity(self, user: str, password: str) -> None:
        """Switch credentials on the same socket (same 5-tuple)."""
        self.user = user
        self.password = password
        self.key = hashlib.md5(f"{user}:{self.realm}:{password}".encode()).digest()

    @staticmethod
    def _software(attributes: list[tuple[int, bytes]]) -> bool:
        return any(attr_type == ATTR_SOFTWARE for attr_type, _ in attributes)

    @staticmethod
    def _parse(reply: bytes, transaction: bytes) -> tuple[int, list[tuple[int, bytes]], bytes]:
        msg_type, length = struct.unpack("!HH", reply[:4])
        assert reply[8:20] == transaction, "transaction id mismatch"
        body = reply[HEADER_LEN : HEADER_LEN + length]
        attributes: list[tuple[int, bytes]] = []
        offset = 0
        while offset < len(body):
            attr_type, attr_length = struct.unpack("!HH", body[offset : offset + 4])
            value = body[offset + 4 : offset + 4 + attr_length]
            attributes.append((attr_type, value))
            offset += 4 + attr_length + ((4 - attr_length % 4) % 4)
        return msg_type, attributes, body

    @staticmethod
    def _error_code(attributes: list[tuple[int, bytes]]) -> int | None:
        for attr_type, value in attributes:
            if attr_type == ATTR_ERROR_CODE:
                return value[2] * 100 + value[3]
        return None

    @staticmethod
    def _lifetime(attributes: list[tuple[int, bytes]]) -> int | None:
        for attr_type, value in attributes:
            if attr_type == ATTR_LIFETIME:
                return struct.unpack("!I", value)[0]
        return None

    def _nonce(self, attributes: list[tuple[int, bytes]]) -> str:
        for attr_type, value in attributes:
            if attr_type == ATTR_NONCE:
                return value.decode()
        return ""

    # -- assertions ------------------------------------------------------

    def check(self, name: str, condition: bool, detail: str = "") -> None:
        name = f"{self.prefix}{name}"
        if condition:
            print(f"ok: {name}" + (f" {detail}" if detail else ""))
        else:
            self.failures += 1
            print(f"FAIL: {name}" + (f" {detail}" if detail else ""))

    # -- steps -----------------------------------------------------------

    def challenge(self) -> None:
        transaction = self._transaction()
        frame = self._encode(
            METHOD_ALLOCATE,
            CLASS_REQUEST,
            transaction,
            [
                self._attribute(ATTR_REQUESTED_TRANSPORT, bytes([TRANSPORT_UDP, 0, 0, 0])),
                self._attribute(ATTR_EVEN_PORT, b"\x80"),
            ],
        )
        self._send(frame)
        reply, _ = self.socket.recvfrom(65535)
        msg_type, attributes, _ = self._parse(reply, transaction)
        code = self._error_code(attributes)
        self.nonce = self._nonce(attributes)
        self.check(
            "challenge",
            msg_type & 0x0110 == 0x0110 and code == 401 and bool(self.nonce),
            f"code={code}",
        )

    def allocate_frame(self, transaction: bytes) -> bytes:
        return self.build_request(
            METHOD_ALLOCATE,
            transaction,
            [
                self._attribute(ATTR_REQUESTED_TRANSPORT, bytes([TRANSPORT_UDP, 0, 0, 0])),
                self._attribute(ATTR_LIFETIME, struct.pack("!I", 300)),
                self._attribute(ATTR_EVEN_PORT, b"\x80"),
            ],
            authenticate=True,
        )

    def check_allocate(
        self,
        reply: bytes,
        transaction: bytes,
        label: str = "allocate",
        show_lifetime: bool = True,
    ) -> tuple[str, int] | None:
        msg_type, attributes, _ = self._parse(reply, transaction)
        code = self._error_code(attributes)
        lifetime = self._lifetime(attributes)
        relayed = None
        for attr_type, value in attributes:
            if attr_type == ATTR_XOR_RELAYED_ADDRESS:
                relayed = self._decode_xor_address(value, transaction)
        self.check(
            label,
            msg_type & 0x0110 == 0x0100 and code is None and relayed is not None,
            (
                f"code={code} lifetime={lifetime} software={self._software(attributes)}"
                if show_lifetime
                else f"code={code} software={self._software(attributes)}"
            ),
        )
        # A relay of the wrong family would make the client send to an address
        # that cannot carry its traffic (`requested_address_family` modes cover
        # the explicit requests). The port is never printed: it changes per run.
        if relayed is not None:
            relay_v6 = ":" in relayed[0]
            self.check(
                f"{label}-family",
                relay_v6 == (self.af == socket.AF_INET6),
                f"relay-family={'inet6' if relay_v6 else 'inet'}",
            )
            if self.show_relay:
                print(f"info: relay={relayed[0]}:{relayed[1]}")
        return relayed

    def allocate(self) -> tuple[str, int] | None:
        transaction = self._transaction()
        return self.check_allocate(self.exchange(self.allocate_frame(transaction)), transaction)

    def refresh(self, seconds: int) -> None:
        msg_type, attributes, _ = self.request(
            METHOD_REFRESH,
            [self._attribute(ATTR_LIFETIME, struct.pack("!I", seconds))],
            authenticate=True,
        )
        code = self._error_code(attributes)
        lifetime = self._lifetime(attributes)
        # RFC 8656 §7.2: the server default is the floor, so asking for less
        # than 600 s gets 600 s from both coturn and this server.
        if seconds == 0:
            expected = 0
        else:
            expected = seconds if seconds > self.default_lifetime else self.default_lifetime
        self.check(
            f"refresh-{seconds}",
            msg_type & 0x0110 == 0x0100 and code is None and lifetime == expected,
            f"code={code} lifetime={lifetime}",
        )

    def refresh_without_lifetime(self) -> None:
        # RFC 8656 §8.2: absent LIFETIME → server default.
        msg_type, attributes, _ = self.request(METHOD_REFRESH, [], authenticate=True)
        code = self._error_code(attributes)
        lifetime = self._lifetime(attributes)
        self.check(
            "refresh-no-lifetime",
            msg_type & 0x0110 == 0x0100 and code is None and lifetime == self.default_lifetime,
            f"code={code} lifetime={lifetime}",
        )

    def expect_error(
        self, label: str, method: int, attributes: list[bytes], expected: int
    ) -> None:
        _, attributes, _ = self.request(method, attributes, authenticate=True)
        code = self._error_code(attributes)
        self.check(label, code == expected, f"code={code}")

    def expect_error_with_tid(
        self,
        label: str,
        method: int,
        transaction: bytes,
        attributes: list[bytes],
        expected: int,
    ) -> None:
        reply = self.exchange(
            self.build_request(method, transaction, attributes, authenticate=True)
        )
        _, parsed, _ = self._parse(reply, transaction)
        code = self._error_code(parsed)
        self.check(label, code == expected, f"code={code}")

    def refresh_expect(self, seconds: int, expected: int) -> None:
        _, attributes, _ = self.request(
            METHOD_REFRESH,
            [self._attribute(ATTR_LIFETIME, struct.pack("!I", seconds))],
            authenticate=True,
        )
        code = self._error_code(attributes)
        if self.strict_refresh:
            self.check(f"refresh-error-{seconds}", code == expected, f"code={code}")
        else:
            # coturn is lenient here (it answers 200 and resurrects the
            # allocation); record the observation, do not judge it as a defect.
            print(f"info: refresh-after-release code={code}")

    def create_permission(self, peer: tuple[str, int]) -> None:
        # The XOR mask binds the peer address to the transaction id, so the id
        # has to exist before the attributes are built.
        transaction = self._transaction()
        frame = self._encode(
            METHOD_CREATE_PERMISSION,
            CLASS_REQUEST,
            transaction,
            [
                self._attribute(
                    ATTR_XOR_PEER_ADDRESS, self._xor_address(peer, transaction)
                ),
                self._attribute(ATTR_USERNAME, self.user.encode()),
                self._attribute(ATTR_REALM, self.realm.encode()),
                self._attribute(ATTR_NONCE, self.nonce.encode()),
            ],
        )
        self._send(self._seal(frame))
        reply, received_transaction = self._recv()
        _, attributes, _ = self._parse(reply, received_transaction)
        self.check(
            "create-permission", self._error_code(attributes) is None,
            f"code={self._error_code(attributes)}",
        )

    def channel_bind(self, peer: tuple[str, int]) -> None:
        transaction = self._transaction()
        value = struct.pack("!H", CHANNEL) + b"\0\0"
        frame = self._encode(
            METHOD_CHANNEL_BIND,
            CLASS_REQUEST,
            transaction,
            [
                self._attribute(ATTR_CHANNEL_NUMBER, value),
                self._attribute(ATTR_XOR_PEER_ADDRESS, self._xor_address(peer, transaction)),
                self._attribute(ATTR_USERNAME, self.user.encode()),
                self._attribute(ATTR_REALM, self.realm.encode()),
                self._attribute(ATTR_NONCE, self.nonce.encode()),
            ],
        )
        self._send(self._seal(frame))
        reply, received_transaction = self._recv()
        _, attributes, _ = self._parse(reply, received_transaction)
        self.check(
            "channel-bind", self._error_code(attributes) is None,
            f"code={self._error_code(attributes)}",
        )

    def _recv(self) -> tuple[bytes, bytes]:
        reply, _ = self.socket.recvfrom(65535)
        transaction = reply[8:20]
        return reply, transaction

    def send_to_peer(self, peer: tuple[str, int], payload: bytes) -> None:
        transaction = self._transaction()
        frame = self._encode(
            METHOD_SEND,
            CLASS_INDICATION,
            transaction,
            [
                self._attribute(ATTR_XOR_PEER_ADDRESS, self._xor_address(peer, transaction)),
                self._attribute(ATTR_DATA, payload),
            ],
        )
        self._send(frame)

    def send_channel_data(self, payload: bytes) -> None:
        frame = struct.pack("!HH", CHANNEL, len(payload)) + payload
        self._send(frame)

    def recv_indication(self) -> tuple[bytes | None, str | None]:
        """Return `(data, kind)` of the next Data indication or ChannelData."""
        try:
            reply, source = self.socket.recvfrom(65535)
        except socket.timeout:
            return None, None
        if self.connected and source != self.server:
            return None, f"wrong-source={source}"
        first = reply[0]
        if first & 0xC0 == 0x40:  # ChannelData
            return reply[4:], "ChannelData"
        msg_type, length = struct.unpack("!HH", reply[:4])
        transaction = reply[8:20]
        body = reply[HEADER_LEN : HEADER_LEN + length]
        offset = 0
        data = None
        peer = None
        while offset < len(body):
            attr_type, attr_length = struct.unpack("!HH", body[offset : offset + 4])
            value = body[offset + 4 : offset + 4 + attr_length]
            if attr_type == ATTR_DATA:
                data = value
            elif attr_type == ATTR_XOR_PEER_ADDRESS:
                peer = self._decode_xor_address(value, transaction)[0].encode()
            offset += 4 + attr_length + ((4 - attr_length % 4) % 4)
        # An indication is (method 0x007 | class 01).
        if msg_type & 0x0110 != 0x0010:
            return None, None
        return data, "DataIndication"

    def close(self) -> None:
        self.socket.close()


class TcpRelayProbe(Probe):
    """Same wire/auth code as `Probe`, but over a TCP stream (RFC 6062).

    A TURN-over-TCP connection is framed by the STUN header length, so only the
    transport (`exchange`) and the challenge (`challenge`) differ. The relay's
    data connection is *raw bytes* after a successful `ConnectionBind`.
    """

    def __init__(self, args: argparse.Namespace) -> None:
        super().__init__(args)
        self.tls = bool(getattr(args, "tls", False))
        self.host = args.host
        self.socket.close()
        self.socket = socket.socket(self.af, socket.SOCK_STREAM)
        self.socket.settimeout(args.timeout)
        self.socket.connect(self.server)
        if self.tls:
            self.socket = self._wrap_tls(self.socket)

    def _wrap_tls(self, sock: socket.socket) -> "ssl.SSLSocket":
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        context.check_hostname = False
        context.verify_mode = ssl.CERT_NONE
        return context.wrap_socket(sock, server_hostname=self.host)

    def exchange(self, frame: bytes) -> bytes:
        self.socket.sendall(frame)
        return _read_frame(self.socket)

    def reconnect(self) -> None:
        self.socket.close()
        self.socket = socket.socket(self.af, socket.SOCK_STREAM)
        self.socket.settimeout(self.timeout)
        self.socket.connect(self.server)
        if self.tls:
            self.socket = self._wrap_tls(self.socket)
        self.nonce = ""

    def challenge(self) -> None:
        transaction = self._transaction()
        frame = self._encode(
            METHOD_ALLOCATE,
            CLASS_REQUEST,
            transaction,
            [self._attribute(ATTR_REQUESTED_TRANSPORT, bytes([TRANSPORT_TCP, 0, 0, 0]))],
        )
        reply = self.exchange(frame)
        msg_type, attributes, _ = self._parse(reply, transaction)
        code = self._error_code(attributes)
        self.nonce = self._nonce(attributes)
        self.check(
            "challenge",
            msg_type & 0x0110 == 0x0110 and code == 401 and bool(self.nonce),
            f"code={code}",
        )


def _recv_exact(sock: socket.socket, length: int) -> bytes:
    chunks = []
    while length:
        chunk = sock.recv(length)
        if not chunk:
            raise ConnectionError("connection closed")
        chunks.append(chunk)
        length -= len(chunk)
    return b"".join(chunks)


def _read_frame(sock: socket.socket) -> bytes:
    header = _recv_exact(sock, HEADER_LEN)
    return header + _recv_exact(sock, struct.unpack("!H", header[2:4])[0])


def _read_indication(sock: socket.socket) -> tuple[int, list[tuple[int, bytes]], bytes]:
    """Read one frame without asserting a transaction id.

    Indications are server-generated: `Probe._parse` insists on the id of a
    request we sent, which cannot work here. Returns `(msg_type, attributes,
    transaction_id)`.
    """
    header = _recv_exact(sock, HEADER_LEN)
    msg_type, length = struct.unpack("!HH", header[:4])
    body = _recv_exact(sock, length)
    attributes: list[tuple[int, bytes]] = []
    offset = 0
    while offset < len(body):
        attr_type, attr_length = struct.unpack("!HH", body[offset : offset + 4])
        attributes.append((attr_type, body[offset + 4 : offset + 4 + attr_length]))
        offset += 4 + attr_length + ((4 - attr_length % 4) % 4)
    return msg_type, attributes, header[8:20]


def _connection_id(attributes: list[tuple[int, bytes]]) -> int | None:
    for attr_type, value in attributes:
        if attr_type == ATTR_CONNECTION_ID and len(value) == 4:
            return struct.unpack("!I", value)[0]
    return None


def _tcp_exchange(probe: TcpRelayProbe, frame: bytes) -> bytes:
    probe.socket.sendall(frame)
    return _read_frame(probe.socket)


def _tcp_request(
    probe: TcpRelayProbe,
    method: int,
    attributes: list[bytes],
    *,
    authenticate: bool = True,
) -> tuple[int, list[tuple[int, bytes]], bytes]:
    transaction = probe._transaction()
    probe._last_transaction = transaction
    frame = probe.build_request(
        method, transaction, attributes, authenticate=authenticate
    )
    reply = _tcp_exchange(probe, frame)
    probe._last_reply = reply
    return probe._parse(reply, transaction)


def _bind_data_connection(
    probe: TcpRelayProbe, data: socket.socket, connection_id: int
) -> tuple[int, list[tuple[int, bytes]], int | None]:
    """`ConnectionBind` on a fresh data connection, with its nonce kept local.

    rstun binds nonces to the source `IP:port`, so a 401 challenge returned on
    the data connection must not overwrite the control connection's
    `probe.nonce` (a later `Refresh(LIFETIME=0)` sent there would be rejected).
    Sign with the control connection's nonce first, like coturn's own
    `turnutils_uclient` does; only an explicit 401 triggers a fresh challenge.
    (coturn answers an unsigned bind with a RST, so a blind challenge dance is
    not interoperable.)
    """
    bind_attributes = [
        probe._attribute(ATTR_CONNECTION_ID, struct.pack("!I", connection_id))
    ]
    nonce = probe.nonce
    msg_type = 0
    attributes: list[tuple[int, bytes]] = []
    code: int | None = None
    for attempt in (0, 1):
        transaction = probe._transaction()
        data.sendall(
            probe.build_request(
                METHOD_CONNECTION_BIND,
                transaction,
                bind_attributes,
                authenticate=bool(nonce),
                nonce=nonce,
            )
        )
        reply = _read_frame(data)
        msg_type, attributes, _ = probe._parse(reply, transaction)
        code = probe._error_code(attributes)
        if code == 401 and attempt == 0:
            nonce = probe._nonce(attributes)
            continue
        break
    return msg_type, attributes, code


def _tcp_client_payload(probe: TcpRelayProbe) -> tuple[bytes | None, str | None]:
    """Read one server→client frame over TCP: ChannelData or a Data indication."""
    prefix = _recv_exact(probe.socket, 4)
    first = prefix[0]
    if first & 0xC0 == 0x40:  # ChannelData (§12.5: 4-byte aligned)
        length = struct.unpack("!H", prefix[2:4])[0]
        padded = length + (4 - length % 4) % 4
        return _recv_exact(probe.socket, padded)[:length], "ChannelData"
    rest = _recv_exact(probe.socket, HEADER_LEN - 4)
    header = prefix + rest
    msg_type, length = struct.unpack("!HH", header[:4])
    body = _recv_exact(probe.socket, length)
    transaction = header[8:20]
    data = None
    offset = 0
    while offset < len(body):
        attr_type, attr_length = struct.unpack("!HH", body[offset : offset + 4])
        value = body[offset + 4 : offset + 4 + attr_length]
        if attr_type == ATTR_DATA:
            data = value
        offset += 4 + attr_length + ((4 - attr_length % 4) % 4)
    if msg_type & 0x0110 != 0x0010:
        return None, None
    _ = transaction
    return data, "DataIndication"


def canonical_tcp_control(probe: TcpRelayProbe, hold: float) -> None:
    """A standard UDP-relay TURN allocation carried over a **TCP** control
    connection (this is what `turnutils_uclient -t` does).

    In the multi-instance lab the connection reaches the entry through a TCP
    load balancer, so every request after `Allocate` can be forwarded to a
    different instance; peer→client bytes must come back through the entry's
    writer queue (`PUSH_CLIENT`).
    """
    probe.challenge()
    allocation = _tcp_request(
        probe,
        METHOD_ALLOCATE,
        [
            probe._attribute(ATTR_REQUESTED_TRANSPORT, bytes([TRANSPORT_UDP, 0, 0, 0])),
            probe._attribute(ATTR_LIFETIME, struct.pack("!I", 60)),
        ],
    )
    relayed = probe.check_allocate(
        probe._last_reply, probe._last_transaction, "tcp-control-allocate"
    )
    if relayed is None:
        return

    # A Refresh on the same TCP connection: the entry may forward it.
    _, attributes, _ = _tcp_request(probe, METHOD_REFRESH, [])
    code = probe._error_code(attributes)
    probe.check("tcp-control-refresh", code is None, f"code={code}")

    peer = socket.socket(probe.af, socket.SOCK_DGRAM)
    peer.bind(probe.bind)
    peer.settimeout(1.0)
    peer_address = peer.getsockname()
    transaction = probe._transaction()
    _, attributes, _ = _tcp_request(
        probe,
        METHOD_CREATE_PERMISSION,
        [probe._attribute(ATTR_XOR_PEER_ADDRESS, probe._xor_address(peer_address, transaction))],
    )
    probe.check(
        "tcp-control-create-permission",
        probe._error_code(attributes) is None,
        f"code={probe._error_code(attributes)}",
    )
    transaction = probe._transaction()
    _, attributes, _ = _tcp_request(
        probe,
        METHOD_CHANNEL_BIND,
        [
            probe._attribute(ATTR_CHANNEL_NUMBER, struct.pack("!H", CHANNEL) + b"\0\0"),
            probe._attribute(ATTR_XOR_PEER_ADDRESS, probe._xor_address(peer_address, transaction)),
        ],
    )
    probe.check(
        "tcp-control-channel-bind",
        probe._error_code(attributes) is None,
        f"code={probe._error_code(attributes)}",
    )

    # Send indication over TCP → UDP peer.
    transaction = probe._transaction()
    indication = probe._encode(
        METHOD_SEND,
        CLASS_INDICATION,
        transaction,
        [
            probe._attribute(ATTR_XOR_PEER_ADDRESS, probe._xor_address(peer_address, transaction)),
            probe._attribute(ATTR_DATA, b"tcp-send"),
        ],
    )
    probe.socket.sendall(indication)
    try:
        received = peer.recvfrom(65535)[0]
    except socket.timeout:
        received = None
    probe.check(
        "tcp-control-send-bytes",
        received == b"tcp-send",
        f"bytes={len(received) if received else 0}",
    )

    # Peer → relay → client, delivered over the TCP control connection.
    peer.sendto(b"tcp-back", relayed)
    data, kind = _tcp_client_payload(probe)
    probe.check(
        "tcp-control-peer-to-client",
        data == b"tcp-back",
        f"kind={kind} bytes={len(data) if data else 0}",
    )

    # ChannelData over TCP (4-byte header + payload + padding).
    payload = b"tcp-channel"
    frame = struct.pack("!HH", CHANNEL, len(payload)) + payload
    frame += b"\0" * ((4 - len(payload) % 4) % 4)
    probe.socket.sendall(frame)
    try:
        received = peer.recvfrom(65535)[0]
    except socket.timeout:
        received = None
    probe.check(
        "tcp-control-channel-bytes",
        received == b"tcp-channel",
        f"bytes={len(received) if received else 0}",
    )
    peer.close()

    if probe.show_relay:
        print(f"info: relay={relayed[0]}:{relayed[1]}")
    if hold > 0:
        print("info: holding", flush=True)
        time.sleep(hold)


def canonical_tcp_relay(probe: TcpRelayProbe) -> None:
    """Outbound RFC 6062: Allocate(TCP) → Connect → ConnectionBind → raw bytes.

    Outbound only, on purpose: the *inbound* half is covered by
    `tcp-relay-passive`. coturn 4.6.1's `turnutils_uclient -T/-P` is not used as
    an oracle because it reuses the control nonce on a cross-source-port
    `ConnectionBind`, does not retry the `401` and hangs/floods logs.
    """
    probe.challenge()
    transaction = probe._transaction()
    reply = probe.exchange(
        probe.build_request(
            METHOD_ALLOCATE,
            transaction,
            [
                probe._attribute(ATTR_REQUESTED_TRANSPORT, bytes([TRANSPORT_TCP, 0, 0, 0])),
                probe._attribute(ATTR_LIFETIME, struct.pack("!I", 60)),
            ],
            authenticate=True,
        )
    )
    msg_type, attributes, _ = probe._parse(reply, transaction)
    code = probe._error_code(attributes)
    relayed = None
    for attr_type, value in attributes:
        if attr_type == ATTR_XOR_RELAYED_ADDRESS:
            relayed = probe._decode_xor_address(value, transaction)
    probe.check(
        "tcp-allocate",
        msg_type & 0x0110 == 0x0100 and code is None and relayed is not None,
        f"code={code} software={probe._software(attributes)}",
    )
    probe.check(
        "tcp-allocate-has-no-connection-id",
        _connection_id(attributes) is None,
        "",
    )
    if relayed is None:
        return

    # Peer side: a plain TCP listener. The server dials it from the relay
    # address (§5.2), which is asserted below on the accepted socket.
    peer = socket.socket(probe.af, socket.SOCK_STREAM)
    peer.bind(probe.bind)
    peer.listen(1)
    peer.settimeout(probe.timeout)
    peer_address = peer.getsockname()

    transaction = probe._transaction()
    reply = probe.exchange(
        probe.build_request(
            METHOD_CONNECT,
            transaction,
            [
                probe._attribute(
                    ATTR_XOR_PEER_ADDRESS, probe._xor_address(peer_address, transaction)
                )
            ],
            authenticate=True,
        )
    )
    msg_type, attributes, _ = probe._parse(reply, transaction)
    code = probe._error_code(attributes)
    connection_id = _connection_id(attributes)
    probe.check(
        "connect",
        msg_type & 0x0110 == 0x0100 and code is None and connection_id is not None,
        f"code={code} connection-id={'yes' if connection_id is not None else 'no'}",
    )
    probe.check(
        "connect-has-no-software",
        not probe._software(attributes),
        "coturn alignment: Connect ok is CONNECTION-ID + MESSAGE-INTEGRITY",
    )
    if connection_id is None:
        peer.close()
        return
    if probe.show_relay:
        print(f"info: connection-id={connection_id}")
    connection, seen = peer.accept()
    connection.settimeout(probe.timeout)
    # §5.2: the peer data connection must originate from the relayed address.
    # This holds where the server has SO_REUSEPORT (Linux/macOS, where this lab
    # runs). A Windows server falls back to an ephemeral source port; if this
    # probe is ever run there, assert `seen[0] == relayed[0]` only.
    probe.check(
        "connect-source-is-the-relay-address",
        seen[1] == relayed[1],
        f"source-port-matches-relay-port={seen[1] == relayed[1]}",
    )

    # Client data connection: a **second** TCP connection while the control
    # connection stays open (closing it would release the allocation).
    data = socket.socket(probe.af, socket.SOCK_STREAM)
    data.settimeout(probe.timeout)
    data.connect(probe.server)
    msg_type, attributes, code = _bind_data_connection(probe, data, connection_id)
    probe.check(
        "connection-bind",
        msg_type & 0x0110 == 0x0100 and code is None,
        f"code={code} software={probe._software(attributes)}",
    )

    # Raw bytes both ways (no STUN framing any more, RFC 6062 §3).
    data.sendall(b"client->peer")
    try:
        received = connection.recv(12)
    except socket.timeout:
        received = None
    probe.check(
        "client-to-peer-bytes",
        received == b"client->peer",
        f"bytes={len(received) if received else 0}",
    )

    connection.sendall(b"peer->client")
    try:
        received = _recv_exact(data, 12)
    except (socket.timeout, ConnectionError):
        received = None
    probe.check(
        "peer-to-client-bytes",
        received == b"peer->client",
        f"bytes={len(received) if received else 0}",
    )

    # LIFETIME=0 closes every data connection (RFC 6062 §5.5), control stays.
    transaction = probe._transaction()
    reply = probe.exchange(
        probe.build_request(
            METHOD_REFRESH,
            transaction,
            [probe._attribute(ATTR_LIFETIME, struct.pack("!I", 0))],
            authenticate=True,
        )
    )
    _, attributes, _ = probe._parse(reply, transaction)
    probe.check("refresh-0", probe._error_code(attributes) is None, "")
    try:
        tail = connection.recv(1)
        closed = tail == b""
    except ConnectionError:
        # A RST is just as final as a FIN here.
        closed = True
    except socket.timeout:
        closed = False
    probe.check("lifetime-zero-closes-the-peer-data-connection", closed, "")
    connection.close()
    data.close()
    peer.close()


def canonical_tcp_relay_passive(probe: TcpRelayProbe) -> None:
    """RFC 6062 §5.3 (inbound): a peer dials the relay, the server announces it.

    Sequence: `Allocate(TCP)` → (negative: peer without permission is closed and
    no `ConnectionAttempt` is sent) → `CreatePermission` → peer dials the relayed
    address → `ConnectionAttempt` on the **control** connection → a second
    connection `ConnectionBind`s it → raw bytes both ways → `LIFETIME=0` closes
    the data connection.

    This probe is the inbound RFC 6062 oracle on its own (no `turnutils_uclient
    -P/-T`): coturn 4.6.1's uclient reuses the control connection nonce on a
    cross-source-port `ConnectionBind`, hits the source-binding `401` and hangs
    instead of retrying. The checks are structural (method/class,
    `CONNECTION-ID`, `XOR-PEER-ADDRESS`, the attribute set and raw bytes) so the
    same run against coturn is comparable; coturn sends `FINGERPRINT` on top and
    this probe only asserts presence of the attributes it must have.
    """
    probe.challenge()
    transaction = probe._transaction()
    reply = probe.exchange(
        probe.build_request(
            METHOD_ALLOCATE,
            transaction,
            [
                probe._attribute(ATTR_REQUESTED_TRANSPORT, bytes([TRANSPORT_TCP, 0, 0, 0])),
                probe._attribute(ATTR_LIFETIME, struct.pack("!I", 60)),
            ],
            authenticate=True,
        )
    )
    msg_type, attributes, _ = probe._parse(reply, transaction)
    code = probe._error_code(attributes)
    relayed = None
    for attr_type, value in attributes:
        if attr_type == ATTR_XOR_RELAYED_ADDRESS:
            relayed = probe._decode_xor_address(value, transaction)
    probe.check(
        "tcp-allocate",
        msg_type & 0x0110 == 0x0100 and code is None and relayed is not None,
        f"code={code} software={probe._software(attributes)}",
    )
    if relayed is None:
        return

    # Bind the peer first so the permission below names the exact source IP the
    # inbound connection will come from (permissions are per IP, §8).
    peer = socket.socket(probe.af, socket.SOCK_STREAM)
    peer.bind(probe.bind)
    peer.settimeout(probe.timeout)
    peer_address = peer.getsockname()

    # §5.3 step 3, negative half: no permission → accept then close, and the
    # client is **not** told (coturn: RST, control connection stays silent).
    unpermitted = socket.socket(probe.af, socket.SOCK_STREAM)
    unpermitted.settimeout(probe.timeout)
    unpermitted.connect(relayed)
    closed = False
    try:
        closed = unpermitted.recv(1) == b""
    except ConnectionError:
        closed = True
    except socket.timeout:
        closed = False
    unpermitted.close()
    probe.check("inbound-without-permission-is-closed", closed, "")

    probe.socket.settimeout(1.0)
    silent = True
    try:
        _read_indication(probe.socket)
        silent = False
    except (socket.timeout, ConnectionError):
        silent = True
    finally:
        probe.socket.settimeout(probe.timeout)
    probe.check("inbound-without-permission-has-no-connection-attempt", silent, "")

    transaction = probe._transaction()
    reply = probe.exchange(
        probe.build_request(
            METHOD_CREATE_PERMISSION,
            transaction,
            [
                probe._attribute(
                    ATTR_XOR_PEER_ADDRESS, probe._xor_address(peer_address, transaction)
                )
            ],
            authenticate=True,
        )
    )
    _, attributes, _ = probe._parse(reply, transaction)
    code = probe._error_code(attributes)
    probe.check("create-permission", code is None, f"code={code}")

    peer.connect(relayed)
    msg_type, attributes, transaction = _read_indication(probe.socket)
    connection_id = _connection_id(attributes)
    announced = None
    for attr_type, value in attributes:
        if attr_type == ATTR_XOR_PEER_ADDRESS:
            announced = probe._decode_xor_address(value, transaction)
    probe.check(
        "connection-attempt-indication",
        msg_type & 0x0110 == 0x0010 and connection_id is not None,
        f"connection-id={'yes' if connection_id is not None else 'no'}",
    )
    probe.check(
        "connection-attempt-peer-address",
        announced == (peer_address[0], peer_address[1]),
        f"matches-dialling-peer={announced == (peer_address[0], peer_address[1])}",
    )
    probe.check("connection-attempt-has-software", probe._software(attributes), "")
    probe.check(
        "connection-attempt-has-no-message-integrity",
        not any(attr_type == ATTR_MESSAGE_INTEGRITY for attr_type, _ in attributes),
        "RFC 5389 §7.3.1: indications are not authenticated",
    )
    if connection_id is None:
        peer.close()
        return
    if probe.show_relay:
        print(f"info: connection-id={connection_id}")

    # `ConnectionBind` on a fresh connection, then raw bytes (RFC 6062 §3).
    data = socket.socket(probe.af, socket.SOCK_STREAM)
    data.settimeout(probe.timeout)
    data.connect(probe.server)
    msg_type, attributes, code = _bind_data_connection(probe, data, connection_id)
    probe.check(
        "connection-bind",
        msg_type & 0x0110 == 0x0100 and code is None,
        f"code={code} software={probe._software(attributes)}",
    )

    data.sendall(b"client->peer")
    try:
        received = peer.recv(12)
    except socket.timeout:
        received = None
    probe.check(
        "client-to-peer-bytes",
        received == b"client->peer",
        f"bytes={len(received) if received else 0}",
    )

    peer.sendall(b"peer->client")
    try:
        received = _recv_exact(data, 12)
    except (socket.timeout, ConnectionError):
        received = None
    probe.check(
        "peer-to-client-bytes",
        received == b"peer->client",
        f"bytes={len(received) if received else 0}",
    )

    # §5.5: LIFETIME=0 closes every data connection it owns.
    transaction = probe._transaction()
    reply = probe.exchange(
        probe.build_request(
            METHOD_REFRESH,
            transaction,
            [probe._attribute(ATTR_LIFETIME, struct.pack("!I", 0))],
            authenticate=True,
        )
    )
    _, attributes, _ = probe._parse(reply, transaction)
    probe.check("refresh-0", probe._error_code(attributes) is None, "")
    try:
        tail = peer.recv(1)
        closed = tail == b""
    except ConnectionError:
        closed = True
    except socket.timeout:
        closed = False
    probe.check("lifetime-zero-closes-the-inbound-data-connection", closed, "")
    data.close()
    peer.close()


def canonical_lifecycle(probe: Probe) -> None:
    probe.challenge()
    transaction = probe._transaction()
    frame = probe.allocate_frame(transaction)
    relayed = probe.check_allocate(probe.exchange(frame), transaction)
    if relayed is None:
        return

    # Same transaction id = retransmission: 200 and the same relay.
    retransmit = probe.check_allocate(
        probe.exchange(frame), transaction, "allocate-retransmit"
    )
    probe.check(
        "allocate-retransmit-same-relay",
        retransmit == relayed,
        f"same={retransmit == relayed}",
    )
    # A new transaction id on the same 5-tuple is an allocation mismatch.
    new_transaction = probe._transaction()
    reply = probe.exchange(probe.allocate_frame(new_transaction))
    _, attributes, _ = probe._parse(reply, new_transaction)
    probe.check(
        "allocate-new-tid-437",
        probe._error_code(attributes) == 437,
        f"code={probe._error_code(attributes)}",
    )

    probe.refresh(300)
    probe.refresh(60)
    probe.refresh_without_lifetime()
    probe.refresh(0)
    # After LIFETIME=0 the allocation is gone: Refresh is 437.
    probe.refresh_expect(60, 437)


def canonical_relay(probe: Probe) -> None:
    probe.challenge()
    relayed = probe.allocate()
    if relayed is None:
        return

    peer = socket.socket(probe.af, socket.SOCK_DGRAM)
    peer.bind(probe.bind)
    # 1s, not 0.5s: under a loaded host (full lab + coturn in parallel) the
    # relay round trip occasionally exceeds half a second, which surfaced as
    # `send-indication-bytes bytes=0` and a false diff against coturn.
    peer.settimeout(1.0)
    peer_address = peer.getsockname()

    probe.create_permission(peer_address)
    probe.channel_bind(peer_address)

    # Send indication (client → relay → peer).
    probe.send_to_peer(peer_address, b"send-indication")
    try:
        received = peer.recvfrom(65535)[0]
    except socket.timeout:
        received = None
    probe.check(
        "send-indication-bytes",
        received == b"send-indication",
        f"bytes={len(received) if received else 0}",
    )

    # Peer → relay → client: with a channel bound this must be ChannelData.
    peer.sendto(b"peer-to-client", relayed)
    data, kind = probe.recv_indication()
    probe.check(
        "peer-to-client-bytes",
        data == b"peer-to-client",
        f"kind={kind} bytes={len(data) if data else 0}",
    )

    # ChannelData (client → relay → peer).
    probe.send_channel_data(b"channel-data")
    try:
        received = peer.recvfrom(65535)[0]
    except socket.timeout:
        received = None
    probe.check(
        "channel-data-bytes",
        received == b"channel-data",
        f"bytes={len(received) if received else 0}",
    )

    # Declared length longer than the datagram → silently dropped.
    lying = struct.pack("!HH", CHANNEL, 20) + b"abc"
    probe.socket.sendto(lying, probe.server)
    try:
        received = peer.recvfrom(65535)[0]
    except socket.timeout:
        received = None
    probe.check(
        "lying-channel-data-dropped",
        received is None,
        f"received={received!r}",
    )
    peer.close()


def _fnv1a(data: bytes) -> int:
    value = 0xCBF29CE484222325
    for byte in data:
        value ^= byte
        value = (value * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return value


def _cluster_owner(
    client_ip: str, client_port: int, listen_port: int, ids: tuple[str, ...]
) -> str:
    """Mirror rstun's member ring (`src/cluster.rs`) for test port selection."""
    points = []
    for member_id in sorted(ids):
        for replica in range(16):
            raw = member_id.encode() + b"#" + struct.pack("!I", replica)
            points.append((_fnv1a(raw), member_id))
    points.sort()
    if ":" in client_ip:
        address = socket.inet_pton(socket.AF_INET6, client_ip)
        family = b"\x06"
    else:
        address = socket.inet_aton(client_ip)
        family = b"\x04"
    raw_key = (
        family
        + address
        + struct.pack("!H", client_port)
        + b"\x00"
        + struct.pack("!H", listen_port)
    )
    target = _fnv1a(raw_key)
    for point, member_id in points:
        if point >= target:
            return member_id
    return points[0][1]


def canonical_multi_instance(probe: Probe, server_b: tuple[str, int]) -> None:
    """Cross-instance ownership: the same 5-tuple driven through two instances.

    Every step after the first `Allocate` is sent to the *other* instance, so a
    regression to "each instance owns its own copy" shows up as 437 / a second
    relay address / a silent data-plane drop.
    """
    server_a = probe.server

    # 1. Allocate on instance A.
    probe.challenge()
    transaction = probe._transaction()
    allocate = probe.allocate_frame(transaction)
    relayed = probe.check_allocate(
        probe.exchange(allocate), transaction, "multi-allocate-on-a"
    )
    if relayed is None:
        return

    # 2. The byte-identical retransmission through instance B is idempotent and
    #    returns the same relay address (not a second allocation).
    probe.server = server_b
    retransmitted = probe.check_allocate(
        probe.exchange(allocate), transaction, "multi-retransmit-on-b"
    )
    probe.check(
        "multi-retransmit-same-relay",
        retransmitted == relayed,
        f"a={relayed} b={retransmitted}",
    )

    # 3. A new transaction id on the same 5-tuple is 437, never a new relay.
    transaction = probe._transaction()
    reply = probe.exchange(probe.allocate_frame(transaction))
    _, attributes, _ = probe._parse(reply, transaction)
    code = probe._error_code(attributes)
    probe.check("multi-new-transaction-is-437", code == 437, f"code={code}")

    # 4. Refresh through B: 200 with the server default lifetime.
    probe.refresh_without_lifetime()

    # 5. CreatePermission + ChannelBind through B.
    peer = socket.socket(probe.af, socket.SOCK_DGRAM)
    peer.bind(probe.bind)
    peer.settimeout(1.0)
    peer_address = peer.getsockname()
    probe.create_permission(peer_address)
    probe.channel_bind(peer_address)

    # 6. Send / ChannelData through B reach the peer.
    probe.send_to_peer(peer_address, b"multi-send")
    try:
        received = peer.recvfrom(65535)[0]
    except socket.timeout:
        received = None
    probe.check(
        "multi-send-via-entry",
        received == b"multi-send",
        f"bytes={len(received) if received else 0}",
    )

    probe.send_channel_data(b"multi-channel")
    try:
        received = peer.recvfrom(65535)[0]
    except socket.timeout:
        received = None
    probe.check(
        "multi-channel-via-entry",
        received == b"multi-channel",
        f"bytes={len(received) if received else 0}",
    )

    # 7. Peer → relay → client is delivered through the entry instance that
    #    created the allocation.
    peer.sendto(b"multi-back", relayed)
    data, kind = probe.recv_indication()
    probe.check(
        "multi-peer-to-client",
        data == b"multi-back",
        f"kind={kind} bytes={len(data) if data else 0}",
    )
    peer.close()

    # 8. Release through B; the same 5-tuple is unknown on A afterwards.
    probe.refresh(0)
    probe.server = server_a
    probe.expect_error(
        "multi-refresh-after-release",
        METHOD_REFRESH,
        [probe._attribute(ATTR_LIFETIME, struct.pack("!I", 300))],
        437,
    )

    # 9. Connected UDP client on entry B whose allocation lives on owner A:
    #    peer→client must arrive from B's listener socket (a connected socket
    #    accepts only that source, so the old owner-direct path times out).
    listener_port = server_b[1]
    connected = None
    for _ in range(256):
        candidate = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        candidate.bind(("127.0.0.1", 0))
        source_port = candidate.getsockname()[1]
        if (
            _cluster_owner("127.0.0.1", source_port, listener_port, ("a", "b"))
            == "a"
        ):
            candidate.settimeout(probe.timeout)
            candidate.connect(server_b)
            connected = candidate
            break
        candidate.close()
    probe.check(
        "multi-connected-port",
        connected is not None,
        "owner=a entry=b" if connected is not None else "no port owned by a",
    )
    if connected is None:
        return
    probe.socket.close()
    probe.socket = connected
    probe.connected = True
    probe.server = server_b
    probe.nonce = ""
    probe.prefix = "connected-"
    probe.challenge()
    relayed = probe.allocate()
    if relayed is None:
        return
    peer = socket.socket(probe.af, socket.SOCK_DGRAM)
    peer.bind(probe.bind)
    peer.settimeout(1.0)
    peer_address = peer.getsockname()
    probe.create_permission(peer_address)
    probe.send_to_peer(peer_address, b"connected-out")
    try:
        received = peer.recvfrom(65535)[0]
    except socket.timeout:
        received = None
    probe.check(
        "out-via-entry",
        received == b"connected-out",
        f"bytes={len(received) if received else 0}",
    )
    peer.sendto(b"connected-indication", relayed)
    data, kind = probe.recv_indication()
    probe.check(
        "data-indication-via-entry",
        data == b"connected-indication",
        f"kind={kind} bytes={len(data) if data else 0}",
    )
    probe.channel_bind(peer_address)
    probe.send_channel_data(b"connected-channel-out")
    try:
        received = peer.recvfrom(65535)[0]
    except socket.timeout:
        received = None
    probe.check(
        "channel-out-via-entry",
        received == b"connected-channel-out",
        f"bytes={len(received) if received else 0}",
    )
    peer.sendto(b"connected-channel-back", relayed)
    data, kind = probe.recv_indication()
    probe.check(
        "channel-data-via-entry",
        data == b"connected-channel-back",
        f"kind={kind} bytes={len(data) if data else 0}",
    )
    peer.close()
    probe.refresh(0)


def canonical_wrong_user(
    probe: Probe, other_user: str, other_password: str
) -> None:
    primary_user, primary_password = probe.user, probe.password
    probe.challenge()
    relayed = probe.allocate()
    if relayed is None:
        return

    peer = socket.socket(probe.af, socket.SOCK_DGRAM)
    peer.bind(probe.bind)
    peer_address = peer.getsockname()

    probe.set_identity(other_user, other_password)
    probe.expect_error(
        "wrong-user-refresh",
        METHOD_REFRESH,
        [probe._attribute(ATTR_LIFETIME, struct.pack("!I", 300))],
        441,
    )
    transaction = probe._transaction()
    probe.expect_error_with_tid(
        "wrong-user-create-permission",
        METHOD_CREATE_PERMISSION,
        transaction,
        [probe._attribute(ATTR_XOR_PEER_ADDRESS, probe._xor_address(peer_address, transaction))],
        441,
    )
    transaction = probe._transaction()
    probe.expect_error_with_tid(
        "wrong-user-release",
        METHOD_REFRESH,
        transaction,
        [probe._attribute(ATTR_LIFETIME, struct.pack("!I", 0))],
        441,
    )
    transaction = probe._transaction()
    probe.expect_error_with_tid(
        "wrong-user-channel-bind",
        METHOD_CHANNEL_BIND,
        transaction,
        [
            probe._attribute(ATTR_CHANNEL_NUMBER, struct.pack("!HH", 0x4000, 0)),
            probe._attribute(
                ATTR_XOR_PEER_ADDRESS, probe._xor_address(peer_address, transaction)
            ),
        ],
        441,
    )

    # The owner can still use the allocation: none of the 441 attempts may have
    # deleted or modified it.
    probe.set_identity(primary_user, primary_password)
    _, attributes, _ = probe.request(
        METHOD_REFRESH, [probe._attribute(ATTR_LIFETIME, struct.pack("!I", 300))],
        authenticate=True,
    )
    lifetime = [
        struct.unpack("!I", value)[0]
        for attr_type, value in attributes
        if attr_type == ATTR_LIFETIME
    ]
    probe.check(
        "wrong-user-owner-kept-allocation",
        bool(lifetime) and lifetime[0] >= 300,
        f"lifetime={lifetime}",
    )
    peer.close()


def canonical_permission_limit(probe: Probe) -> None:
    probe.challenge()
    if probe.allocate() is None:
        return
    first = ("127.0.0.1", 9)
    second = ("127.0.0.2", 9)
    third = ("127.0.0.3", 9)

    # One request with more peers than the remaining quota: 508, nothing added.
    transaction = probe._transaction()
    probe.expect_error_with_tid(
        "permission-limit-combined",
        METHOD_CREATE_PERMISSION,
        transaction,
        [
            probe._attribute(ATTR_XOR_PEER_ADDRESS, probe._xor_address(first, transaction)),
            probe._attribute(ATTR_XOR_PEER_ADDRESS, probe._xor_address(second, transaction)),
        ],
        508,
    )
    # The failed request installed nothing, so a single peer still succeeds.
    probe.create_permission(second)
    transaction = probe._transaction()
    probe.expect_error_with_tid(
        "permission-limit-single",
        METHOD_CREATE_PERMISSION,
        transaction,
        [probe._attribute(ATTR_XOR_PEER_ADDRESS, probe._xor_address(first, transaction))],
        508,
    )
    # ChannelBind installs an implicit permission and shares the same cap.
    transaction = probe._transaction()
    probe.expect_error_with_tid(
        "permission-limit-channel-bind",
        METHOD_CHANNEL_BIND,
        transaction,
        [
            probe._attribute(ATTR_CHANNEL_NUMBER, struct.pack("!H", CHANNEL) + b"\0\0"),
            probe._attribute(ATTR_XOR_PEER_ADDRESS, probe._xor_address(third, transaction)),
        ],
        508,
    )


def canonical_loopback(probe: Probe) -> None:
    probe.challenge()
    relayed = probe.allocate()
    if relayed is None:
        return
    # Only meaningful against a wildcard listener: the exact-address checks
    # cannot see 127.0.0.1:<listen-port>, the loopback rule must.
    targets = [probe.server, (probe.bind[0], 9)]
    for index, target in enumerate(targets):
        transaction = probe._transaction()
        probe.expect_error_with_tid(
            f"loopback-peer-{index}",
            METHOD_CREATE_PERMISSION,
            transaction,
            [probe._attribute(ATTR_XOR_PEER_ADDRESS, probe._xor_address(target, transaction))],
            403,
        )


def canonical_auth(probe: Probe, wait: float) -> None:
    probe.challenge()
    if wait > 0:
        time.sleep(wait)
    msg_type, attributes, transaction = probe.request(
        METHOD_ALLOCATE,
        [
            probe._attribute(ATTR_REQUESTED_TRANSPORT, bytes([TRANSPORT_UDP, 0, 0, 0])),
            probe._attribute(ATTR_LIFETIME, struct.pack("!I", 60)),
        ],
        authenticate=True,
    )
    code = probe._error_code(attributes)
    if wait > 0:
        # RFC 8656 §9.2: an expired nonce is 438 with a fresh NONCE.
        probe.check("expired-nonce-438", code == 438 and bool(probe._nonce(attributes)),
                    f"code={code}")
    else:
        success = msg_type & 0x0110 == 0x0100
        relayed = any(
            attr_type == ATTR_XOR_RELAYED_ADDRESS for attr_type, _ in attributes
        )
        probe.check("authenticated-allocate", success and code is None and relayed,
                    f"code={code}")
        if not success:
            return
        _, attributes, _ = probe.request(
            METHOD_REFRESH,
            [probe._attribute(ATTR_LIFETIME, struct.pack("!I", 0))],
            authenticate=True,
        )
        probe.check("release", code is None and probe._error_code(attributes) is None,
                    f"code={probe._error_code(attributes)}")


def rest_password(secret: str, username: str) -> str:
    """coturn `use-auth-secret`: base64(HMAC-SHA1(secret, username))."""
    digest = hmac.new(secret.encode(), username.encode(), hashlib.sha1).digest()
    return base64.b64encode(digest).decode()


def canonical_rest(probe: Probe, secret: str, label: str) -> None:
    """TURN REST API credentials: valid / expired / wrong secret / `:` label.

    Independent of the server's own implementation: the password is computed
    here from the documented coturn rule, so a shared mistake cannot hide.
    """
    def case(name: str, expiry_offset: int, secret_used: str, *, expect_ok: bool = True) -> tuple[bool, int | None]:
        # Every case uses a **fresh 5-tuple**: an existing allocation must not
        # shadow the credential check (coturn answers 437 before 401 in that
        # shape, which would hide the thing this mode is about).
        probe.reconnect()
        probe.challenge()
        username = f"{int(time.time()) + expiry_offset}:{label}"
        probe.set_identity(username, rest_password(secret_used, username))
        transaction = probe._transaction()
        reply = probe.exchange(probe.allocate_frame(transaction))
        msg_type, attributes, _ = probe._parse(reply, transaction)
        code = probe._error_code(attributes)
        success = msg_type & 0x0110 == 0x0100
        if expect_ok:
            probe.check(name, success and code is None, f"code={code}")
        else:
            probe.check(name, code == 401 and not success, f"code={code}")
        return success, code

    def release() -> None:
        probe.request(
            METHOD_REFRESH,
            [probe._attribute(ATTR_LIFETIME, struct.pack("!I", 0))],
            authenticate=True,
        )

    valid, _ = case("rest-valid", 600, secret)
    if valid:
        release()

    # Expired: 401, never 438 — the nonce is fine, the username is not.
    probe.reconnect()
    probe.challenge()
    username = f"{int(time.time()) - 10}:{label}"
    probe.set_identity(username, rest_password(secret, username))
    transaction = probe._transaction()
    reply = probe.exchange(probe.allocate_frame(transaction))
    msg_type, attributes, _ = probe._parse(reply, transaction)
    code = probe._error_code(attributes)
    probe.check(
        "rest-expired-401",
        code == 401 and msg_type & 0x0110 != 0x0100,
        f"code={code}",
    )

    # Wrong secret: the derived password differs, so the MAC cannot match.
    case("rest-wrong-secret-401", 600, "not-the-secret", expect_ok=False)

    # The label is opaque and may itself contain the separator: coturn splits
    # on the **first** `:` only, and so must we (design §9 risk row).
    probe.reconnect()
    probe.challenge()
    colon_label = f"{label}:with:colons"
    username = f"{int(time.time()) + 600}:{colon_label}"
    probe.set_identity(username, rest_password(secret, username))
    transaction = probe._transaction()
    reply = probe.exchange(probe.allocate_frame(transaction))
    msg_type, attributes, _ = probe._parse(reply, transaction)
    code = probe._error_code(attributes)
    success = msg_type & 0x0110 == 0x0100
    probe.check("rest-label-with-colons", success and code is None, f"code={code}")
    if success:
        release()



# ---------------------------------------------------------------------------
# RFC 5780 cluster federation (--alt-peer)
# ---------------------------------------------------------------------------


def _stun_addr(value: bytes) -> tuple[str, int] | None:
    if len(value) < 4:
        return None
    family = value[1]
    port = struct.unpack("!H", value[2:4])[0]
    if family == 1 and len(value) >= 8:
        return (socket.inet_ntop(socket.AF_INET, value[4:8]), port)
    if family == 2 and len(value) >= 20:
        return (socket.inet_ntop(socket.AF_INET6, value[4:20]), port)
    return None


def _stun_encode_addr(address: tuple[str, int]) -> bytes:
    ip, port = address
    if ":" in ip:
        return b"\x00\x02" + struct.pack("!H", port) + socket.inet_pton(socket.AF_INET6, ip)
    return b"\x00\x01" + struct.pack("!H", port) + socket.inet_pton(socket.AF_INET, ip)


def _stun_attrs(body: bytes) -> list[tuple[int, bytes]]:
    out = []
    offset = 0
    while offset + 4 <= len(body):
        attr_type, length = struct.unpack("!HH", body[offset:offset + 4])
        value = body[offset + 4:offset + 4 + length]
        out.append((attr_type, value))
        offset += 4 + ((length + 3) // 4) * 4
    return out


def canonical_rfc5780_federation(args, servers, alt_port: int) -> None:
    if alt_port <= 0:
        raise ValueError("rfc5780-federation needs --alt-port")
    timeout = max(args.timeout, 4.0)
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.bind(("127.0.0.1", 0))
    sock.settimeout(timeout)
    failures = 0
    counter = [0]
    key = hashlib.md5(
        f"{args.user}:{args.realm}:{args.password}".encode()
    ).digest()
    nonce = [""]

    def check(name: str, condition: bool, detail: str = "") -> None:
        nonlocal failures
        if condition:
            print(f"ok: {name}" + (f" {detail}" if detail else ""))
        else:
            print(f"FAIL: {name}" + (f" {detail}" if detail else ""))
            failures += 1

    def fmt_addr(address: tuple[str, int] | None) -> str:
        return "none" if address is None else f"{address[0]}:{address[1]}"

    def send_recv(ip: str, port: int, transaction: bytes, frame: bytes):
        sock.sendto(frame, (ip, port))
        try:
            data, source = sock.recvfrom(4096)
        except (TimeoutError, socket.timeout):
            return None, "timed out"
        if len(data) < HEADER_LEN:
            return None, f"short response ({len(data)} bytes)"
        msg_type, length = struct.unpack("!HH", data[:4])
        if data[8:20] != transaction:
            return None, f"wrong transaction id from {source[0]}:{source[1]}"
        attrs = _stun_attrs(data[HEADER_LEN:HEADER_LEN + length])
        return (source, msg_type, attrs), None

    def challenge(ip: str, port: int):
        transaction = b"\xaa" * 12
        header = struct.pack("!HHI", 0x0001, 0, MAGIC_COOKIE) + transaction
        reply, err = send_recv(ip, port, transaction, header)
        if err is not None or reply is None:
            return err or "challenge timed out"
        for attr_type, value in reply[2]:
            if attr_type == ATTR_NONCE:
                nonce[0] = value.decode()
        if not nonce[0]:
            return "challenge response did not include NONCE"
        return None

    def padded_attr(attr_type: int, value: bytes) -> bytes:
        return (
            struct.pack("!HH", attr_type, len(value))
            + value
            + b"\0" * ((4 - len(value) % 4) % 4)
        )

    def signed_request(transaction: bytes, flags: int | None) -> bytes:
        attrs = []
        if flags is not None:
            attrs.append(struct.pack("!HHI", ATTR_CHANGE_REQUEST, 4, flags))
        attrs.append(padded_attr(ATTR_USERNAME, args.user.encode()))
        attrs.append(padded_attr(ATTR_REALM, args.realm.encode()))
        attrs.append(padded_attr(ATTR_NONCE, nonce[0].encode()))
        body = b"".join(attrs)
        frame = struct.pack("!HHI", 0x0001, len(body), MAGIC_COOKIE) + transaction + body
        adjusted = len(frame) - HEADER_LEN + 24
        prefix = frame[:2] + struct.pack("!H", adjusted) + frame[4:]
        mac = hmac.new(key, prefix, hashlib.sha1).digest()
        return prefix + struct.pack("!HH", ATTR_MESSAGE_INTEGRITY, 20) + mac

    def exchange(ip: str, port: int, flags: int | None):
        counter[0] += 1
        transaction = bytes([counter[0] & 0xFF]) * 12
        frame = signed_request(transaction, flags)
        return send_recv(ip, port, transaction, frame)

    err = challenge(servers[0][0], servers[0][1])
    if err is not None:
        check("challenge", False, err)
        sock.close()
        return failures

    def parse_ok(reply):
        if reply is None:
            return None, None, None, None
        source, msg_type, attrs = reply
        origin = None
        other = None
        error = None
        for attr_type, value in attrs:
            if attr_type == ATTR_RESPONSE_ORIGIN and origin is None:
                origin = _stun_addr(value)
            elif attr_type == ATTR_OTHER_ADDRESS and other is None:
                other = _stun_addr(value)
            elif attr_type == ATTR_ERROR_CODE and error is None and len(value) >= 4:
                error = value[2] * 100 + value[3]
        return source, msg_type, (origin, other), error

    def expect_binding(label: str, target: tuple[str, int], flags: int | None,
                       expected_source: tuple[str, int],
                       expected_origin: tuple[str, int],
                       expected_other: tuple[str, int]) -> None:
        reply, err = exchange(target[0], target[1], flags)
        if err is not None:
            check(label, False, err)
            return
        source, msg_type, pair, error = parse_ok(reply)
        origin, other = pair
        check(
            f"{label}-source",
            source == expected_source,
            f"got={fmt_addr(source)} expected={fmt_addr(expected_source)}",
        )
        check(
            f"{label}-attrs",
            msg_type == 0x0101 and origin == expected_origin and other == expected_other,
            f"type=0x{msg_type:04x} origin={fmt_addr(origin)} other={fmt_addr(other)} "
            f"expected={fmt_addr(expected_origin)}/{fmt_addr(expected_other)}",
        )

    def expect_error(label: str, target: tuple[str, int], flags: int | None,
                     expected_source: tuple[str, int], expected_code: int) -> None:
        reply, err = exchange(target[0], target[1], flags)
        if err is not None:
            check(label, False, err)
            return
        source, msg_type, _pair, error = parse_ok(reply)
        check(
            f"{label}-source",
            source == expected_source,
            f"got={fmt_addr(source)} expected={fmt_addr(expected_source)}",
        )
        check(
            f"{label}-error",
            error == expected_code,
            f"code={error} expected={expected_code} type=0x{msg_type:04x}",
        )

    primary_port = servers[0][1]
    if args.peer_down:
        a_ip, b_ip = servers[0][0], servers[1][0]
        a_primary = (a_ip, primary_port)
        a_alt = (a_ip, alt_port)
        b_primary = (b_ip, primary_port)
        b_alt = (b_ip, alt_port)
        expect_binding(
            "peer-down-no-change", a_primary, None,
            a_primary, a_primary, b_alt,
        )
        expect_binding(
            "peer-down-change-port", a_primary, 0x02,
            a_alt, a_alt, b_primary,
        )
        expect_error("peer-down-change-ip", a_primary, 0x04, a_primary, 500)
        expect_error("peer-down-change-both", a_primary, 0x06, a_primary, 500)
        sock.close()
        return failures

    members = []
    count = len(servers)
    for index, (ip, port) in enumerate(servers):
        successor = servers[(index + 1) % count]
        predecessor = servers[(index - 1) % count]
        members.append((f"m{index}", (ip, port), (successor[0], port), (predecessor[0], port)))

    for name, primary, successor, predecessor in members:
        self_primary = primary
        self_alt = (primary[0], alt_port)
        succ_primary = successor
        succ_alt = (successor[0], alt_port)
        pred_primary = predecessor
        pred_alt = (predecessor[0], alt_port)
        expect_binding(f"{name}-no-change", self_primary, None,
                       self_primary, self_primary, succ_alt)
        expect_binding(f"{name}-change-port", self_primary, 0x02,
                       self_alt, self_alt, succ_primary)
        expect_binding(f"{name}-change-ip", self_primary, 0x04,
                       succ_primary, succ_primary, self_alt)
        expect_binding(f"{name}-change-both", self_primary, 0x06,
                       succ_alt, succ_alt, self_primary)
        # Direct probe of the alt socket: it is the diagonal of the predecessor pair.
        expect_binding(f"{name}-alt-direct", self_alt, None,
                       self_alt, self_alt, pred_primary)
        expect_binding(f"{name}-alt-change-ip", self_alt, 0x04,
                       pred_alt, pred_alt, self_primary)
        # Direct probe of OTHER-ADDRESS (successor's alt socket).
        expect_binding(f"{name}-other-direct", succ_alt, None,
                       succ_alt, succ_alt, self_primary)
        expect_binding(f"{name}-other-change-ip", succ_alt, 0x04,
                       self_alt, self_alt, succ_primary)

    sock.close()
    return failures


def main() -> int:
    parser = argparse.ArgumentParser(description="minimal TURN client probe")
    parser.add_argument(
        "mode",
        choices=(
            "lifecycle",
            "relay",
            "auth",
            "wrong-password",
            "wrong-user",
            "loopback",
            "permission-limit",
            "rest",
            "tcp-relay",
            "tcp-relay-passive",
            "multi-instance",
            "tcp-control",
            "rfc5780-federation",
        ),
    )
    parser.add_argument("--server", required=True, help="host:port of the TURN server")
    parser.add_argument(
        "--server-b", default="",
        help="host:port of the second instance (multi-instance mode)",
    )
    parser.add_argument(
        "--server-c", default="",
        help="host:port of the third instance (rfc5780-federation 3-ring)",
    )
    parser.add_argument(
        "--alt-port", type=int, default=0,
        help="RFC 5780 federation alt port (rfc5780-federation mode)",
    )
    parser.add_argument(
        "--peer-down", action="store_true",
        help="assert 500 for peer-emitted paths after the peer was stopped",
    )
    parser.add_argument("--user", default="turnuser")
    parser.add_argument("--password", default="turnpass")
    parser.add_argument("--realm", default="example.org")
    parser.add_argument("--other-user", default="otheruser")
    parser.add_argument("--other-password", default="otherpass")
    parser.add_argument("--timeout", type=float, default=2.0)
    parser.add_argument(
        "--default-lifetime", type=int, default=600,
        help="server default allocation lifetime (RFC 8656: values below it become it)",
    )
    parser.add_argument(
        "--lenient-refresh", action="store_true",
        help="record (do not fail) Refresh-after-release, for the coturn comparison",
    )
    parser.add_argument(
        "--rest-secret", default="", help="TURN REST API secret (rest mode)")
    parser.add_argument(
        "--rest-label", default="alice", help="REST username label (rest mode)")
    parser.add_argument(
        "--wait", type=float, default=0.0,
        help="seconds to hold the nonce before using it (auth mode)",
    )
    parser.add_argument(
        "--family", choices=("inet", "inet6"), default="inet",
        help="client/peer address family (inet6 binds ::1 and asserts an IPv6 relay)",
    )
    parser.add_argument(
        "--tls", action="store_true",
        help="wrap the TCP connection in TLS (tcp-control against turns:)",
    )
    parser.add_argument(
        "--hold", type=float, default=0.0,
        help="seconds to keep the connection open after the flow (tcp-control)",
    )
    parser.add_argument(
        "--show-relay", action="store_true",
        help="print the relayed transport address (its port changes per run)",
    )
    args = parser.parse_args()

    # `[::1]:34980` for IPv6, `127.0.0.1:34980` for IPv4.
    server = args.server
    if server.startswith("["):
        host, _, rest = server[1:].partition("]")
        port = rest[1:] if rest.startswith(":") else ""
    else:
        host, _, port = server.rpartition(":")
    if not host or not port.isdigit():
        print(f"invalid --server {args.server!r}", file=sys.stderr)
        return 2
    args.host = host
    args.port = int(port)

    def _split_server(text: str) -> tuple[str, int]:
        if text.startswith("["):
            host, _, rest = text[1:].partition("]")
            port = rest[1:] if rest.startswith(":") else ""
        else:
            host, _, port = text.rpartition(":")
        return host, int(port)

    server_b = None
    if args.server_b:
        host_b, port_b = _split_server(args.server_b)
        if not host_b or not port_b:
            print(f"invalid --server-b {args.server_b!r}", file=sys.stderr)
            return 2
        server_b = (host_b, port_b)

    server_c = None
    if args.server_c:
        host_c, port_c = _split_server(args.server_c)
        if not host_c or not port_c:
            print(f"invalid --server-c {args.server_c!r}", file=sys.stderr)
            return 2
        server_c = (host_c, port_c)

    if args.mode == "rfc5780-federation":
        servers = [(host, int(port))]
        if server_b is None:
            print("FAIL: rfc5780-federation mode needs --server-b")
            return 1
        servers.append(server_b)
        if server_c is not None:
            servers.append(server_c)
        failures = canonical_rfc5780_federation(args, servers, args.alt_port)
        return 1 if failures else 0

    probe = (
        TcpRelayProbe(args)
        if args.mode in ("tcp-relay", "tcp-relay-passive", "tcp-control")
        else Probe(args)
    )
    try:
        if args.mode == "lifecycle":
            canonical_lifecycle(probe)
        elif args.mode == "relay":
            canonical_relay(probe)
        elif args.mode == "auth":
            canonical_auth(probe, args.wait)
        elif args.mode == "wrong-user":
            canonical_wrong_user(probe, args.other_user, args.other_password)
        elif args.mode == "loopback":
            canonical_loopback(probe)
        elif args.mode == "permission-limit":
            canonical_permission_limit(probe)
        elif args.mode == "rest":
            if not args.rest_secret:
                print("FAIL: rest mode needs --rest-secret")
                return 1
            canonical_rest(probe, args.rest_secret, args.rest_label)
        elif args.mode == "tcp-relay":
            canonical_tcp_relay(probe)
        elif args.mode == "tcp-relay-passive":
            canonical_tcp_relay_passive(probe)
        elif args.mode == "tcp-control":
            canonical_tcp_control(probe, args.hold)
        elif args.mode == "multi-instance":
            if server_b is None:
                print("FAIL: multi-instance mode needs --server-b")
                return 1
            canonical_multi_instance(probe, server_b)
        else:
            probe.challenge()
            probe.key = b"definitely-not-the-password"
            msg_type, attributes, _ = probe.request(
                METHOD_ALLOCATE,
                [
                    probe._attribute(ATTR_REQUESTED_TRANSPORT, bytes([TRANSPORT_UDP, 0, 0, 0])),
                    probe._attribute(ATTR_LIFETIME, struct.pack("!I", 60)),
                ],
                authenticate=True,
            )
            code = probe._error_code(attributes)
            probe.check("wrong-password", code == 401, f"code={code}")
    finally:
        probe.close()
    return 1 if probe.failures else 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, TimeoutError) as error:
        # Keep the output greppable: a dead port must read as a failed check,
        # not a Python traceback.
        print(f"FAIL: probe aborted: {error}")
        sys.exit(1)
