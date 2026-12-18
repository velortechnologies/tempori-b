"""Run the offline ARM64 motor demo in Bird Shell, no NIC or device access."""
import os
import select
import signal
import subprocess
import time

def prompt():
    data = b""
    end = time.monotonic() + 30
    while not data.endswith(b"bsh> "):
        if not select.select([p.stdout], [], [], max(0, end-time.monotonic()))[0]:
            raise RuntimeError(data[-600:])
        chunk = os.read(p.stdout.fileno(), 4096)
        if not chunk:
            raise RuntimeError(data[-600:])
        data += chunk
    return data

p = subprocess.Popen(["./run-bird", "smp=3", "user=bsh"], start_new_session=True,
                     env=dict(os.environ, TEMPORI_MOTOR_SIM="1"),
                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
try:
    prompt()
    for args, marker in [
        ("status 0x1237", "decoded 0x1237 Enabled"),
        ("sim 772832 772712", "pos=772712 Stopped"),
        ("sim -11 0", "pos=0 Stopped"),
        ("sim 0 4097", "usage: motor-demo"),
    ]:
        p.stdin.write(("motor-demo " + args + "\r").encode())
        p.stdin.flush()
        response = prompt()
        if marker.encode() not in response:
            raise RuntimeError(response[-500:])
        print(args, "OK")
finally:
    if p.poll() is None:
        os.killpg(p.pid, signal.SIGTERM)
    p.wait(timeout=5)
