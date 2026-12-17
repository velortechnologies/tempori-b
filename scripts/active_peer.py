"""Peer for the isolated QEMU Ethernet stream; no host LAN traffic."""
import struct
from importlib import import_module

net = import_module("net-smoke")


def check(peer, console, until, cold=False):
    def command(cmd):
        console.write(cmd.encode() + b"\r")
        console.flush()

    def frame(proto):
        n = int.from_bytes(net.read(peer, 4), "big")
        f = net.read(peer, n)
        assert f[:12] == net.GW + net.NIC and f[23] == proto, f.hex()
        assert f[26:34] == net.LOCAL + net.ROUTER
        return f[34:14 + int.from_bytes(f[16:18], "big")]

    def send(proto, data):
        ip = struct.pack("!BBHHHBBH4s4s", 69, 0, len(data)+20, 1, 0, 64, proto, 0, net.ROUTER, net.LOCAL)
        net.send(peer, (net.NIC+net.GW+b"\x08\x00"+net.checked(ip, 10)+data).ljust(60,b"\0"))

    def result(want):
        data = until().split(b"\r\n",1)[-1]
        assert want in data, (want, data[-300:])
        print(data[:90], flush=True)

    command("ping 10.0.2.2")
    if cold:
        net.expect(peer,net.arp(net.BC,net.NIC,1,net.LOCAL,net.ZERO,net.ROUTER))
        net.send(peer,net.arp(net.NIC,net.GW,2,net.ROUTER,net.NIC,net.LOCAL))
    req = frame(1)
    assert req[0] == 8
    send(1,net.checked(bytes(4)+req[4:],2))
    result(b"reply from 10.0.2.2:")
    command("nslookup bird.test 10.0.2.2")
    req = frame(17)
    sport, port = struct.unpack("!HH",req[:4])
    assert port == 53 and req[20:] == b"\x04bird\x04test\0\0\1\0\1"
    answer = req[8:10]+b"\x81\x80\0\1\0\1"+bytes(4)+req[20:]+bytes.fromhex("c00c000100010000002a0004")+net.LOCAL
    wrong = bytes([answer[0]^1])+answer[1:-4]+bytes([1,2,3,4])
    net.send(peer,net.udp(wrong,53,dst_port=sport))
    net.send(peer,net.udp(answer,53,dst_port=sport))
    result(b"10.0.2.15")
    if not cold:
        command("ping bird.test")
        resolver = bytes([10,0,2,3])
        net.expect(peer,net.arp(net.BC,net.NIC,1,net.LOCAL,net.ZERO,resolver))
        net.send(peer,net.arp(net.NIC,net.GW,2,resolver,net.NIC,net.LOCAL))
        raw=net.read(peer,int.from_bytes(net.read(peer,4),"big"))
        assert raw[30:34]==resolver and raw[36:38]==bytes([0,53])
        net.send(peer,net.udp(raw[42:44]+answer[2:-4]+net.ROUTER,53,dst_port=int.from_bytes(raw[34:36],"big"),neighbor=resolver))
        req=frame(1)
        send(1,net.checked(bytes(4)+req[4:],2))
        result(b"reply from 10.0.2.2:")
    command("nc -u 10.0.2.2 9000 one two")
    req = frame(17)
    assert req[8:]==b"one two"
    net.send(peer,net.udp(b"response",9000,dst_port=int.from_bytes(req[:2],"big")))
    result(b"response")
    command("nc 10.0.2.2 8000 hello")
    first = frame(6)
    assert first[13]==2
    sport, port, seq = struct.unpack("!HHI",first[:8])
    assert port==8000
    repeat = frame(6)
    assert repeat[:8]==first[:8] and repeat[13]==2
    def segment(seq, ack, flags, data=b""):
        body = struct.pack("!HHIIBBHHH",port,sport,seq,ack&0xffffffff,80,flags,4096,0,0)+data
        pseudo = net.ROUTER+net.LOCAL+struct.pack("!HH",6,len(body))
        send(6,net.checked(pseudo+body,28)[12:])
    segment(123,seq+1,18)
    data = frame(6)
    if len(data)==(data[12]>>4)*4:
        data=frame(6)
    assert data[(data[12]>>4)*4:]==b"hello", data.hex()
    segment(124,seq+6,24,b"world")
    for _ in range(4):
        reply=frame(6)
        if reply[13]&1:
            break
    assert reply[13]&1
    segment(129,seq+7,17)
    assert frame(6)[13]&16
    result(b"world")
    command("nc 10.0.2.2 8080")
    syn = frame(6)
    sport, port, seq = struct.unpack("!HHI",syn[:8])
    segment(0,seq+1,20)
    result(b"connection reset")
    command("ping 192.0.2.10")
    result(b"no route")
    print("DNS, ICMP, UDP, TCP retransmit + FIN OK",flush=True)
