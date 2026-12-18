"""Isolated Ethernet peer: QEMU stream netdev (BE32 length + raw frame)."""
import os
import select
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time
from pathlib import Path

NIC = bytes.fromhex("525400123456")
GW = bytes.fromhex("020000000002")
LOCAL = bytes([10, 0, 2, 15])
ROUTER = bytes([10, 0, 2, 2])
BC = b"\xff" * 6
ZERO = bytes(6)


def arp(dst, src, op, spa, tha, tpa):
    return (dst + src + struct.pack("!HHHBBH", 0x806, 1, 0x800, 6, 4, op)
            + src + spa + tha + tpa).ljust(60, b"\0")


def checked(data, offset):
    padded = data + bytes(len(data) % 2)
    total = sum(v for v, in struct.iter_unpack("!H", padded))
    check = (~(total % 65535)) & 65535 if total % 65535 else (0 if total else 65535)
    return data[:offset] + struct.pack("!H", check) + data[offset+2:]


def ping(seq, size, reply=False, *, src=ROUTER, dst=LOCAL, flags=0, ttl=37,
         version=0x45, proto=1, kind=8, code=0, length=None):
    payload = bytes((i + seq) % 256 for i in range(size))
    if reply:
        src, dst, flags, ttl, kind = LOCAL, ROUTER, 0x4000, 64, 0
    body = checked(struct.pack("!BBHHH", kind, code, 0, 0x7069, seq) + payload, 2)
    header = struct.pack("!BBHHHBBH4s4s", version, 0, 28+size if length is None else length,
                         0 if reply else 123, flags, ttl, proto, 0, src, dst)
    frame = (GW+NIC if reply else NIC+GW) + b"\x08\x00" + checked(header, 10) + body
    return frame.ljust(60, b"\0" if reply else b"\xa5")


def check_echo(peer):
    base = ping(42, 27)
    invalid = [base[:-1], BC + base[6:], base[:6] + BC + base[12:],
               base[:24] + bytes([base[24] ^ 1]) + base[25:],
               base[:-1] + bytes([base[-1] ^ 1])]
    invalid.extend(ping(42, 27, **opts) for opts in (
        dict(src=LOCAL), dict(src=bytes(4)), dict(src=ROUTER[:3]+b"\xff"),
        dict(dst=ROUTER), dict(flags=0x2000), dict(flags=1), dict(flags=0x8000),
        dict(ttl=0), dict(version=0x46), dict(version=0x65), dict(proto=17),
        dict(kind=0), dict(code=1), dict(length=27), dict(length=65535)))
    sizes = [0, 1, 2, 17, 18, 19, 56, 57, 511, 512, 1471, 1472]
    expected = []
    for i in range(32):
        if i < len(invalid):
            send(peer, invalid[i])
        size = sizes[i % len(sizes)]
        send(peer, ping(i, size, flags=0x4000 if i%2 else 0))
        expected.append(ping(i, size, reply=True))
        if i < 24 or i == 31:
            for frame in expected:
                expect(peer, frame)
            expected.clear()


def udp(payload, port, reply=False, *, dst_port=7007, omit=False,
        length=None, pseudo_src=None, flags=0, neighbor=ROUTER, hw=GW):
    src, dst = (LOCAL, neighbor) if reply else (neighbor, LOCAL)
    sport, dport = (dst_port, port) if reply else (port, dst_port)
    n = 8 + len(payload)
    body = struct.pack("!HHHH", sport, dport, n if length is None else length, 0) + payload
    if not omit:
        pseudo = (pseudo_src or src) + dst + struct.pack("!HH", 17, n)
        body = checked(pseudo + body, 18)[12:]
        if body[6:8] == bytes(2):
            body = body[:6] + b"\xff\xff" + payload
    ip = struct.pack("!BBHHHBBH4s4s", 0x45, 0, 20+n, 0 if reply else 123,
                     0x4000 if reply else flags, 64 if reply else 39, 17, 0, src, dst)
    frame = (hw+NIC if reply else NIC+hw) + b"\x08\x00" + checked(ip, 10) + body
    return frame.ljust(60, b"\0" if reply else b"\xa5")


def check_udp(peer):
    base = udp(b"pi" * 17, 54000)
    bad = [base[:-1], base[:-1] + bytes([base[-1] ^ 1]), BC + base[6:],
           udp(b"pi", 0), udp(b"pi", 7007), udp(b"pi", 54000, dst_port=7008),
           udp(b"pi", 54000, pseudo_src=LOCAL), udp(b"pi", 54000, flags=0x2000)]
    bad += [udp(b"pi", 54000, length=n, omit=True) for n in (0, 7, 8, 11, 65535)]
    expected = []
    sizes = [0, 1, 2, 17, 18, 19, 255, 512, 1471, 1472]
    for i in range(32):
        if i < len(bad):
            send(peer, bad[i])
        payload = bytes((i+j) % 256 for j in range(sizes[i % len(sizes)]))
        send(peer, udp(payload, 54000+i, omit=i%3 == 0))
        expected.append(udp(payload, 54000+i, reply=True))
        if i < 16 or i%8 == 7:
            for frame in expected:
                expect(peer, frame)
            expected.clear()


def send(peer, frame):
    peer.sendall(struct.pack("!I", len(frame)) + frame)


def read(peer, n):
    data = b""
    while len(data) < n:
        part = peer.recv(n - len(data))
        if not part:
            raise RuntimeError("unexpected link close")
        data += part
    return data


def expect(peer, frame):
    n, = struct.unpack("!I", read(peer, 4))
    if n != len(frame):
        raise RuntimeError(f"expected {len(frame)} bytes, got {n}")
    data = read(peer, n)
    if data != frame:
        raise RuntimeError(f"got {data.hex()}, expected {frame.hex()}")


def boot(opts):
    with tempfile.TemporaryDirectory() as d, socket.socket(socket.AF_UNIX) as server:
        path = str(Path(d) / "lan")
        server.bind(path)
        server.listen(1)
        server.settimeout(10)
        p = subprocess.Popen(["./run-bird", *opts.split(), "user=nettest"],
            env=dict(os.environ, TEMPORI_NET_SOCKET=path),
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            start_new_session=True)
        log = bytearray()
        try:
            peer, _ = server.accept()
            with peer:
                peer.settimeout(9)
                expect(peer, arp(BC, NIC, 1, LOCAL, ZERO, ROUTER))
                send(peer, arp(NIC, GW, 2, ROUTER, NIC, LOCAL))
                # No incoming UDP or further RX to kick the driver's TX path.
                expect(peer, udp(b"pi", 9000, reply=True, dst_port=7026))
                other, hw = bytes([10,0,2,33]), bytes.fromhex("022233445533")
                expect(peer, arp(BC, NIC, 1, LOCAL, ZERO, other))
                send(peer, arp(NIC, hw, 2, other, NIC, LOCAL))
                expect(peer, udp(b"second",9011,reply=True,dst_port=7026,neighbor=other,hw=hw))
                for i, size in enumerate([0, 1, 17, 18, 19, 255, 1471, 1472] * 2):
                    payload = bytes((i+j) % 256 for j in range(size))
                    dest = dict(neighbor=other, hw=hw) if i % 2 else {}
                    local_port = [7026,18026,49152][i % 3]
                    send(peer, udp(payload, 56000+i, dst_port=local_port, **dest))
                    expect(peer, udp(payload, 56000+i, reply=True, dst_port=local_port, **dest))
                bad = arp(BC, GW, 1, ROUTER, ZERO, LOCAL)
                # A following valid request fences every rejected frame.
                expected=[]
                for i in range(32):
                    mac = bytes([2, 34, 51, 68, 85, i])
                    ip = bytes([10, 0, 2, 100+i])
                    if i < 6:
                        pkt = bytearray(bad)
                        pkt[[12, 14, 18, 21, 22, 41][i]] ^= 0x42
                        send(peer, pkt)
                    send(peer, arp(BC if i%2==0 else NIC, mac, 1, ip, ZERO, LOCAL))
                    expected.append(arp(mac, NIC, 2, LOCAL, mac, ip))
                    if i < 8 or i%8 == 7:
                        for frame in expected:
                            expect(peer, frame)
                        expected.clear()
                check_echo(peer)
                check_udp(peer)
                deadline = time.monotonic()+4
                while time.monotonic()<deadline and b"] 0: ready" not in log:
                    for f in select.select([p.stdout,peer],[],[],0.1)[0]:
                        if f is peer:
                            raise RuntimeError("extra outgoing frame or lost link")
                        data=os.read(f.fileno(),8192)
                        if not data:
                            raise RuntimeError("early guest exit")
                        log.extend(data)
                for marker in (b"armed RX crash probe", b"fault EC=60 ISS=9", b"armed fault + reset + reclaim OK",
                               b"gateway ARP learned", b"SDK timeout + TX OK", b"DHCP renew/rebind OK", b"dual link DHCP install and withdraw OK", b"IRQ48 + six EL0 processes + page balance OK",
                               b"proc: lifecycle OK", b"] 0: ready"):
                    if marker not in log:
                        raise RuntimeError("missing "+str(marker))
        finally:
            try:
                tail,_=p.communicate(b"\x01x",timeout=1)
            except subprocess.TimeoutExpired:
                os.killpg(p.pid,signal.SIGTERM)
                tail,_=p.communicate(timeout=3)
            log.extend(tail)
            if sys.exc_info()[0]:
                print(log.decode(errors="replace")[-1700:],flush=True)
        print(opts, "gateway + 32 ARP + 32 ICMP + 32 UDP replies + SDK TX + 16 SDK replies + 39 drops + fault/restart OK",flush=True)


if __name__=="__main__":
    for _ in range(int(sys.argv[1]) if len(sys.argv)>1 else 1):
        for config in ("smp=2","smp=3","smp=8 isolated=2 dedicated=3 bare=7"):
            boot(config)
