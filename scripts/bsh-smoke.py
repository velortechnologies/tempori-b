"""Drive the real QEMU UART, checking the response after each line."""
import os
import sys
import select
import subprocess
import time

from board import BOARD, run_bird

isolated = "--isolated" in sys.argv
# Without arguments run-bird starts the shell on all cores.
args = f"{BOARD.reserved} user=bsh" if isolated else ""
single = "--single" in sys.argv
if single:
    args = "smp=1 user=bsh"
p = subprocess.Popen(run_bird(args), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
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
    boot = expect(b"Bird Shell\r\nbsh> ")
    assert boot.count(b"vfsd: /bird/sys + /bird/proc + /bird/dev mounted")==1
    for cpu in range(0 if single else BOARD.cores):
        role = {2: "isolated", 3: "dedicated"}.get(cpu, "shared") if isolated else "shared"
        if f"smp: CPU{cpu} {role} online".encode() not in boot:
            raise RuntimeError(boot[-1500:])
    if not single and boot.count(b"affinity OK") != BOARD.cores - 1:
        raise RuntimeError(boot[-1500:])
    cases = [
        (b"cat /bird/proc/self/status", b"Pid: 3\nCPU: 0\nState: waiting-rpc\n"),
        (b"cat /bird/proc/self/status", b"Pid: 4\nCPU: 0\nState: waiting-rpc\n"),
        (b"ls /bird/proc", b"self/\r\n1/\r\n2/\r\n5/\r\n"),
        (b"ls /bird/proc/3", b"ls: no such directory\r\n"),
        (b"ls /bird/proc/01", b"ls: no such directory\r\n"),
        (b"ls /proc", b"ls: no such directory\r\n"),
        (b"cd /bird/proc", b""),
        (b"cat 1/status", b"Pid: 1\nCPU: 0\nState: waiting-child\n"),
        (b"cat 2/status", b"Pid: 2\nCPU: 0\nState: serving\n"),
        (b"ls self", b"status\r\nfd/\r\n"),
        (b"ls self/status", b"ls: not a directory\r\n"),
        (b"cd /", b""),
        (b"/sbin/./vfsd", b"bsh: unknown command\r\n"),
        (b"ls", b"bird/\r\nbin/\r\ndev/\r\netc/\r\nsbin/\r\n"),
        (b"ls /bin", b"bsh\r\nls\r\nenv\r\ncat\r\nenable\r\ngpiotest\r\nimu\r\nip\r\nnc\r\nnetstat\r\nnslookup\r\nping\r\nps\r\nreadlink\r\nrestart\r\nstart\r\n"),
        (b"ls /sbin", b"init\r\ncapd\r\nprocd\r\nvfsd\r\n"),
        (b"ls /etx\x7fc", b"hostname\r\n"),
        (b"ls /dev", b""),
        (b"ls /missing", b"ls: no such directory\r\n"),
        (b"ls /bin/bsh", b"ls: not a directory\r\n"),
        (b"ls /bin /etc", b"usage: ls [path]\r\n"),
        (b"unknown", b"bsh: unknown command\r\n"),
        (b"env", b"PATH=/bin\r\n"),
        (b"BIRD=Kira", b""),
        (b"env", b"PATH=/bin\r\nBIRD=Kira\r\n"),
        (b"BIRD=Pi", b""),
        (b"unset PATH", b""),
        *[(name, b"bsh: unknown command\r\n") for name in
          (b"ping", b"nc", b"nslookup", b"ps", b"ip", b"enable", b"start", b"restart", b"imu", b"gpiotest")],
        (b"/bin/start bad", b"service: unknown\r\n"),
        (b"ls", b"bsh: unknown command\r\n"),
        (b"/bin/ls /etc", b"hostname\r\n"),
        (b"/bin/env", b"BIRD=Pi\r\n"),
        (b"PATH=/missing:/bin", b""),
        (b"ls /sbin", b"init\r\ncapd\r\nprocd\r\nvfsd\r\n"),
        (b"9BAD=no", b"bsh: invalid name\r\n"),
        (b"EMPTY=", b""),
        (b"/etc/hostname", b"bsh: not executable\r\n"),
        (b"A=" + b"x"*240, b"bsh: environment full\r\n"),
    ]
    cases += [
        (b"ls /sys", b"ls: no such directory\r\n"),
        (b"ls /bird", b"sys/\r\nproc/\r\ndev/\r\n"),
        (b"ls /bird/dev", b""),
        (b"ls /bird/dev/i2c0", b"ls: no such directory\r\n"),
        (b"ls /bird/sysx", b"ls: no such directory\r\n"),
        (b"cat /bird/sys/cpu/0", b"housekeeping\n"),
        (b"cd /bird", b""),
        (b"cd sys/cpu", b""),
        (b"cat 0", b"housekeeping\n"),
        (b"cat 2", b"isolated\n" if isolated else b"shared\n"),
        (b"cat 3", b"dedicated\n" if isolated else b"shared\n"),
        (b"ls ../memory", b"free_pages\r\nbytes\r\n"),
        (b"ls ../bare", b""),
        (b"cat ../drivers/leases", b"0\n"),
        (b"cd /", b""),
    ]
    cases += [(b"ls /etc", b"hostname\r\n")] * 100
    cases += [
        (b"env", b"BIRD=Pi\r\nPATH=/missing:/bin\r\nEMPTY=\r\n"),
        (b"unset BIRD", b""),
        (b"env", b"PATH=/missing:/bin\r\nEMPTY=\r\n"),
    ]
    cases += [
        (b"cd /etc", b""),
        (b"ls", b"hostname\r\n"),
        (b"cat hostname", b"tempori-b\n"),
        (b"cd hostname", b"cd: not a directory\r\n"),
        (b"cd missing/..", b"cd: no such directory\r\n"),
        (b"cat ./hostname /etc/hostname", b"tempori-b\ntempori-b\n"),
        (b"cat .", b"cat: .: is a directory\r\n"),
        (b"cat absent hostname", b"cat: absent: no such file\r\ntempori-b\n"),
        (b"cat", b"usage: cat FILE...\r\n"),
        (b"../bin/cat ../etc//hostname", b"tempori-b\n"),
        (b"cd ..", b""),
        (b"cd ../../bin", b""),
        (b"PATH=.", b""),
        (b"cat ../etc/hostname", b"tempori-b\n"),
        (b"./ls ../etc", b"hostname\r\n"),
        (b"cd", b""),
        (b"/bin/ls", b"bird/\r\nbin/\r\ndev/\r\netc/\r\nsbin/\r\n"),
    ]
    if single:
        cases = [(cmd,reply) for cmd,reply in cases if cmd not in (b"cat 2", b"cat 3")]
    for cmd, reply in cases:
        p.stdin.write(cmd + b"\r")
        p.stdin.flush()
        output = expect(b"bsh> ")
        if not output.endswith(b"\r\n" + reply + b"bsh> "):
            raise RuntimeError(output)
    p.stdin.write(b"\x04")
    p.stdin.flush()
    expect(b"] 0: ready")
    print(f"bsh: {len(cases)} commands and Ctrl+D passed")
finally:
    if p.poll() is None:
        try:
            p.communicate(b"\x01x", timeout=4)
        except subprocess.TimeoutExpired:
            os.killpg(p.pid, 15)
            p.wait(timeout=3)
