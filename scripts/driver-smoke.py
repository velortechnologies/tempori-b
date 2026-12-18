"""A real second PL011 with a host-side byte peer, no guest loopback."""
import os
from pathlib import Path
import select
import signal
import socket
import subprocess
import sys
import tempfile
import time

def boot(opts):
    with tempfile.TemporaryDirectory() as d, socket.socket(socket.AF_UNIX) as server:
        path = str(Path(d) / "uart")
        server.bind(path)
        server.listen(1)
        p = subprocess.Popen(["./run-bird", *opts.split(), "user=drivers"],
            env=dict(os.environ, TEMPORI_UART1="unix:"+path),
            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, start_new_session=True)
        out = bytearray()
        wire = bytearray()
        peer = None
        try:
            end = time.monotonic() + 16
            while time.monotonic() < end and b"] 0: ready" not in out:
                streams = [p.stdout, peer or server]
                for f in select.select(streams, [], [], 0.1)[0]:
                    if f is server:
                        peer, _ = server.accept()
                    elif f is p.stdout:
                        data = os.read(p.stdout.fileno(),8192)
                        if not data:
                            raise SystemExit(out.decode(errors="replace")[-1400:])
                        out.extend(data)
                    else:
                        b = peer.recv(1)
                        if not b:
                            raise SystemExit("serial closed: "+str(wire))
                        wire.extend(b)
                        if b == b"X":
                            peer.sendall(b"!")
                        elif b == b"R":
                            peer.sendall(bytes([64+wire.count(b"R")]))
                if b"root error" in out and out.endswith(b"\n"):
                    break
        finally:
            if peer:
                peer.close()
            if p.poll() is None:
                try:
                    p.communicate(b"\x01x",timeout=1)
                except subprocess.TimeoutExpired:
                    os.killpg(p.pid,signal.SIGTERM)
                    p.wait(timeout=3)
        if wire!=b"XRARBRCRDRERFRGRH" or not all(mark in out for mark in (
            b"fault EC=36 ISS=6 FAR=4395630592", b"fault EC=32 ISS=15 FAR=4395630592",
            b"DMA signature + limits + exclusive rights OK",
            b"DMA fault + zeroed restart OK", b"UART fault pending masked OK",
            b"8 RX/8 TX + reclaim OK", b"proc: lifecycle OK", b"] 0: ready")):
            raise SystemExit(f"{opts} wire={wire!r}\n"+out.decode(errors="replace")[-1600:])
        print(opts,wire.decode(),"OK",flush=True)

for _ in range(int(sys.argv[1]) if len(sys.argv)>1 else 1):
    for flags in ["smp=2","smp=3","smp=8 isolated=2 dedicated=3 bare=7"]:
        boot(flags)
