"""Drive the real QEMU UART, checking the response after each line."""
import os
import select
import subprocess
import time

p = subprocess.Popen(["./run"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                     stderr=subprocess.STDOUT, start_new_session=True)


def expect(marker):
    deadline = time.monotonic() + 10
    data = b""
    while marker not in data:
        if not select.select([p.stdout], [], [], max(0, deadline - time.monotonic()))[0]:
            raise RuntimeError(data[-500:])
        chunk = os.read(p.stdout.fileno(), 4096)
        if not chunk:
            raise RuntimeError(data[-500:])
        data += chunk
    return data


try:
    expect(b"Bird Shell\r\nbsh> ")
    for cmd, reply in [
        (b"ls", b"bin/\r\ndev/\r\netc/\r\nsbin/\r\n"),
        (b"ls /bin", b"bsh\r\n"),
        (b"ls /sbin", b"init\r\n"),
        (b"ls /etx\x7fc", b"hostname\r\n"),
        (b"ls /dev", b""),
        (b"ls /missing", b"ls: no such directory\r\n"),
        (b"ls /bin/bsh", b"ls: not a directory\r\n"),
        (b"ls /bin /etc", b"usage: ls [/path]\r\n"),
        (b"unknown", b"bsh: unknown command\r\n"),
    ]:
        p.stdin.write(cmd + b"\r")
        p.stdin.flush()
        output = expect(b"bsh> ")
        if not output.endswith(b"\r\n" + reply + b"bsh> "):
            raise RuntimeError(output)
    p.stdin.write(b"\x04")
    p.stdin.flush()
    expect(b"] 0: ready")
    print("bsh: 9 commands and Ctrl+D passed")
finally:
    if p.poll() is None:
        try:
            p.communicate(b"\x01x", timeout=4)
        except subprocess.TimeoutExpired:
            os.killpg(p.pid, 15)
            p.wait(timeout=3)
