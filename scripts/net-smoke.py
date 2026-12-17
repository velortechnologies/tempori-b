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
        p = subprocess.Popen(["./run", *opts.split(), "user=nettest"],
            env=dict(os.environ, TEMPORI_NET_SOCKET=path),
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            start_new_session=True)
        log = bytearray()
        try:
            peer, _ = server.accept()
            with peer:
                peer.settimeout(5)
                expect(peer, arp(BC, NIC, 1, LOCAL, ZERO, ROUTER))
                send(peer, arp(NIC, GW, 2, ROUTER, NIC, LOCAL))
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
                               b"gateway ARP learned", b"IRQ48 + two EL0 processes + page balance OK",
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
        print(opts, "gateway + 32 ARP replies + 6 drops + fault/restart OK",flush=True)


if __name__=="__main__":
    for _ in range(int(sys.argv[1]) if len(sys.argv)>1 else 1):
        for config in ("smp=2","smp=3","smp=8 isolated=2 dedicated=3 bare=7"):
            boot(config)
