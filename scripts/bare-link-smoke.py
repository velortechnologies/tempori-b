"""A bare producer continues across two authorized client lifetimes."""
from importlib import import_module
import subprocess
import select
import time
import os

from board import run_bird

base = run_bird("smp=4 bare=3 barejob=3:/sbin/bareio")
capture = import_module("smp-pair").capture
out = capture(base + ["dynroot=/sbin/broot"], b"bare: denied + restart + image + heartbeat OK")
assert "bare: denied + restart + image + heartbeat OK" in out, out[-800:]
print("bare: restart OK", flush=True)
p = subprocess.Popen(base + ["user=bsh"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                     stderr=subprocess.STDOUT, start_new_session=True)
def shell(cmd=None):
    if cmd:
        p.stdin.write(cmd+b"\r")
        p.stdin.flush()
    buf = b""
    end = time.monotonic()+10
    while not buf.endswith(b"bsh> "):
        assert select.select([p.stdout], [], [], max(0,end-time.monotonic()))[0], buf[-500:]
        data = os.read(p.stdout.fileno(),4096)
        assert data,buf[-500:]
        buf += data
    return buf[:-5].split(b"\r\n",1)[-1].strip()
try:
    shell()
    assert shell(b"cd /bird/sys/bare/3")==b""
    assert shell(b"cat name")==b"motor-control"
    assert shell(b"cat version")==b"1"
    assert shell(b"cat state")==b"running"
    assert shell(b"cat channels").startswith(b"0:commands")
    a=int(shell(b"cat heartbeat"))
    b=int(shell(b"cat heartbeat"))
    assert b>a>0
    print("bare: sysfs motor-control, running, heartbeat",a,b)
finally:
    p.communicate(b"\x01x",timeout=3)
