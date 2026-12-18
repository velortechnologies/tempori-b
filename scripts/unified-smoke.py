"""Interactive CPU0 + live dynamic secondary services and external Ethernet peer."""
from importlib import import_module
import os, select, socket, subprocess, tempfile, time, signal
net=import_module("net-smoke")
def boot(args, fault=False):
    with tempfile.TemporaryDirectory() as d,socket.socket(socket.AF_UNIX) as server:
        server.bind(d+"/lan")
        server.listen(1)
        server.settimeout(12)
        p=subprocess.Popen(["./run-bird",*args.split(),"user=unified"],env=dict(os.environ,TEMPORI_NET_SOCKET=d+"/lan",TEMPORI_TEST_BEACON_FAULT=str(int(fault)),TEMPORI_ENABLE_BEACON=str(int(fault))),
            stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,start_new_session=True)
        def until(marker=b"bsh> "):
            end=time.monotonic()+10
            data=b""
            while marker not in data:
                assert select.select([p.stdout],[],[],max(0,end-time.monotonic()))[0],data[-650:]
                b=os.read(p.stdout.fileno(),4096)
                assert b,data[-650:]
                data+=b
            return data
        def shell(cmd,want=None):
            p.stdin.write(cmd.encode()+b"\r");p.stdin.flush()
            out=until()[:-5].split(b"\r\n",1)[-1].strip().decode()
            if want is not None:assert out==want,(cmd,want,out)
            return out
        def ps():
            return {name:pid for pid,name in [line.split() for line in shell("ps").splitlines()]}
        try:
            peer,_=server.accept()
            with peer:
                peer.settimeout(4)
                def link():
                    net.expect(peer,net.arp(net.BC,net.NIC,1,net.LOCAL,net.ZERO,net.ROUTER))
                    net.send(peer,net.arp(net.NIC,net.GW,2,net.ROUTER,net.NIC,net.LOCAL))
                def exchange():
                    for size in (0,1,1472):
                        msg=b"x"*size
                        net.send(peer,net.udp(msg,56001,dst_port=7026))
                        shell("cat /bird/sys/drivers/leases","1")
                        net.expect(peer,net.udp(msg,56001,reply=True,dst_port=7026))
                until()
                if os.getenv("TEMPORI_FD_TEST")=="1":
                    shell("ls /bird/proc/0/fd","16\r\n33\r\n50")
                    shell("readlink /bird/proc/0/fd/16","/etc/hostname")
                    shell("readlink /bird/proc/0/fd/33","/etc")
                    shell("cat /bird/proc/0/fd/16","tempori-b")
                    shell("cat /bird/proc/0/fd/33/hostname","tempori-b")
                    shell("cat /bird/proc/0/fd/50","bpoll")
                    shell("readlink /bird/proc/0/fd/67","readlink: not a link")
                    print("procfs: FD symlinks OK",flush=True)
                a=ps()
                print(args,a,flush=True)
                if fault:
                    assert "beacon" in a
                    time.sleep(.45)
                    after=ps()
                    assert int(after["beacon"])>=32,after
                    assert after["netd"]==a["netd"]
                    link()
                    exchange()
                    p.stdin.write(b"\x04");p.stdin.flush()
                    assert b"init exit 0" in until(b"] 0: ready")
                    print("boot-enabled beacon recovered after brk; network intact")
                    return
                assert set(a)==set("init procd netd udpd virtio-netd vfsd bsh".split())
                link()
                if os.getenv("TEMPORI_TCP_TEST")=="1":
                    import tcp_peer
                    tcp_peer.check(peer,shell,p.stdin,until)
                    exchange()
                    p.stdin.write(b"\x04");p.stdin.flush()
                    assert b"init exit 0" in until(b"] 0: ready")
                    return
                exchange()
                if args=="smp=3":
                    import active_peer
                    active_peer.check(peer,p.stdin,until)
                shell("ip addr","eth0 10.0.2.15/24")
                shell("cat /bird/sys/net/addr","eth0 10.0.2.15/24")
                assert "net" in shell("ls /bird/dev").splitlines()
                shell("ip route add default via 10.0.2.2 dev eth0","ok")
                assert "0.0.0.0/0 via 10.0.2.2" in shell("ip route")
                remote=bytes([172,16,2,5])
                net.send(peer,net.udp(b"via",56002,dst_port=7026,neighbor=remote))
                net.expect(peer,net.udp(b"via",56002,reply=True,dst_port=7026,neighbor=remote))
                shell("ip route del default dev eth0","ok")
                shell("ip route add default via 172.16.0.1 dev eth0","ip: unavailable or invalid request")
                shell("ip addr replace 10.0.2.15/23 dev eth0","ok")
                if args=="smp=3":
                    import active_peer
                    active_peer.check(peer,p.stdin,until,cold=True)
                shell("ip addr","eth0 10.0.2.15/23")
                shell("ip addr auto dev eth0","ok")
                shell("start net","ok")
                shell("enable beacon","ok")
                assert ps()==a
                shell("start beacon","ok")
                b=ps()
                assert "beacon" in b
                shell("restart beacon","ok")
                assert ps()["beacon"]!=b["beacon"]
                shell("start bad","service: unknown")
                for _ in range(2):
                    shell("restart net","ok")
                    link()
                    b=ps()
                    assert all(b[k]!=a[k] for k in ("netd","udpd","virtio-netd"))
                    assert all(b[k]==a[k] for k in ("init","procd","vfsd","bsh"))
                    exchange()
                    a=b
                p.stdin.write(b"\x04");p.stdin.flush()
                assert b"init exit 0" in until(b"] 0: ready")
                print("UDP concurrent with shell + fresh PIDs + shutdown OK",flush=True)
        finally:
            if p.poll() is None:os.killpg(p.pid,signal.SIGTERM)
            p.wait(timeout=4)
if __name__=="__main__":
    boot("smp=3",True)
    for config in ("smp=2","smp=3","smp=8 isolated=2 dedicated=3 bare=7"):
        boot(config)
