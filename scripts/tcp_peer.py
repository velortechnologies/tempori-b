"""Isolated guest + raw Ethernet peer, no host network socket exposed."""
from importlib import import_module
import struct
import time
net=import_module("net-smoke")


def check(peer,shell,console,until):
    seq={}
    ack={}
    finished=set()
    def send(key,flags,data=b""):
        src,dst=key
        body=struct.pack("!HHIIBBHHH",src,dst,seq[key],ack[key],80,flags,4096,0,0)+data
        pseudo=net.ROUTER+net.LOCAL+struct.pack("!HH",6,len(body))
        segment=net.checked(pseudo+body,28)[12:]
        ip=struct.pack("!BBHHHBBH4s4s",69,0,len(body)+20,1,0,64,6,0,net.ROUTER,net.LOCAL)
        net.send(peer,(net.NIC+net.GW+b"\x08\x00"+net.checked(ip,10)+segment).ljust(60,b"\0"))
        seq[key]+=len(data)+bool(flags&3)

    def packet():
        n=int.from_bytes(net.read(peer,4),"big")
        frame=net.read(peer,n)
        assert frame[23]==6,frame.hex()
        body=frame[34:14+int.from_bytes(frame[16:18],"big")]
        dst,src,s,a=struct.unpack("!HHII",body[:12])
        flags=body[13]
        data=body[(body[12]>>4)*4:]
        key=src,dst
        assert net.checked(net.LOCAL+net.ROUTER+struct.pack("!HH",6,len(body))+body,28)[28:30]==b"\0\0"
        assert not flags&4,(key,flags)
        ack[key]=(s+len(data)+bool(flags&3))&0xffffffff
        if flags&1:
            finished.add(key)
        if data or flags&1:
            send(key,16)
        return key,flags,data

    def wait(key,expected=None,flags=0):
        for _ in range(20):
            k,f,d=packet()
            if k==key and (expected is None or d==expected) and f&flags==flags:
                return
            assert not d,(k,d)
        raise AssertionError(key)

    def connect(src,port):
        k=src,port
        seq[k]=100
        ack[k]=0
        send(k,2)
        wait(k,flags=18)
        send(k,16)
        return k

    print(shell("netstat"),flush=True)
    a=connect(43101,8800)
    time.sleep(.04)
    b=connect(43102,8800)
    time.sleep(.04)
    rows=shell("netstat")
    print(rows,flush=True)
    assert rows.count("ESTABLISHED")==2 and "LISTEN" in rows and "7026" in rows
    send(b,24,b"two")
    wait(b,b"two")
    send(a,24,b"one")
    wait(a,b"one")
    if a not in finished:
        wait(a,flags=1)
    send(a,25,b"tail")
    send(b,24,b"still")
    wait(b,b"still")
    for _ in range(10):
        key,f,d=packet()
        if f==2:
            assert key[0]==8801
            seq[key]=300
            send(key,18)
            break
    wait(key,b"outgoing")
    send(key,24,b"ok")
    wait(key,flags=1)
    for _ in range(10):
        key,f,d=packet()
        if f==2:
            assert key[0]==8804
            seq[key]=0
            send(key,20)
            break
    # Ignore all SYNs on 8805 until the guest reports its timeout.
    time.sleep(5.5)
    assert "8802" in shell("netstat")
    console.write(b"nc -l 8803 hello\r");console.flush()
    time.sleep(.15)
    c=connect(43103,8803)
    send(c,24,b"guest")
    wait(c,b"hello")
    assert b"guest" in until()
    print("TCP SDK, two clients, half-close, netstat and nc -l OK",flush=True)
