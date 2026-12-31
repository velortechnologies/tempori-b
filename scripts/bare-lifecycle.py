"""Interactive shell: independent bare PE3, optional locked PE2."""
import os
import select
import subprocess
import time
import signal

from board import run_bird

p = subprocess.Popen(run_bird("smp=4 bare=2-3 barejob=2:/sbin/bareio barelock=2 user=bsh"),
    stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,start_new_session=True)
def until(marker):
    buf=b""
    end=time.monotonic()+12
    while marker not in buf:
        assert select.select([p.stdout],[],[],max(0,end-time.monotonic()))[0],buf[-1600:]
        data=os.read(p.stdout.fileno(),4096)
        assert data,buf[-1600:]
        buf+=data
    return buf
def command(cmd,want=None):
    p.stdin.write(cmd.encode()+b"\r")
    p.stdin.flush()
    result=until(b"bsh> ")[:-5].split(b"\r\n",1)[-1].strip().decode()
    if want is not None:
        assert result==want,(cmd,want,result)
    return result
try:
    until(b"bsh> ")
    command("barectl status 2","running locked")
    command("cat /bird/sys/bare/2/locked","1")
    h=int(command("cat /bird/sys/bare/2/heartbeat"))
    for op in ["start","restart","stop","load"]:
        command("barectl "+op+" 2"+(" /sbin/barecheck" if op=="load" else ""),"locked")
    command("barectl status 1","invalid CPU or path")
    command("barectl status 3","parked")
    command("barectl start 3","no image")
    command("barectl load 3 /sbin/bareio","ok")
    command("barectl status 3","loaded")
    command("barectl load 3 /etc/hostname","invalid ELF")
    command("barectl start 3","ok")
    command("barectl start 3","busy")
    command("cat /bird/sys/bare/3/name","motor-control")
    free=command("cat /bird/sys/memory/free_pages")
    for _ in range(8):
        command("barectl restart 3","ok")
        command("barectl status 3","running")
    command("cat /bird/sys/memory/free_pages",free)
    command("barectl stop 3","ok")
    command("barectl status 3","exited")
    command("barectl start 3","ok")
    command("barectl load 3 /sbin/barefault","ok")
    command("barectl status 3","running staged")
    command("barectl restart 3","ok")
    time.sleep(.1)
    command("barectl status 3","fault")
    command("barectl load 3 /sbin/bareio","ok")
    command("barectl start 3","ok")
    command("cat /bird/sys/memory/free_pages",free)
    command("barectl load 3 /sbin/bareignore","ok")
    command("barectl restart 3","ok")
    command("barectl load 3 /sbin/barecheck","ok")
    before=int(command("cat /bird/sys/bare/3/heartbeat"))
    command("barectl restart 3","stop timeout")
    command("barectl status 3","running staged")
    assert int(command("cat /bird/sys/bare/3/heartbeat"))>before
    assert int(command("cat /bird/sys/bare/2/heartbeat"))>h
    p.stdin.write(b"\x04");p.stdin.flush()
    until(b"] 0: ready")
    print("locked boot + stage + invalid ELF + restart x8 + fault recovery + stop timeout + page balance OK")
finally:
    if p.poll() is None:
        os.killpg(p.pid,signal.SIGTERM)
    p.wait(timeout=5)
