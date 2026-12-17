"""Prepare local CYW43455 Pi 4 files. Never package WLAN credentials."""
from pathlib import Path
import hashlib, struct, sys

def pack(raw):
    pairs=[]
    for line in raw.splitlines():
        line=line.split(b'#',1)[0].strip()
        if not line: continue
        key,eq,val=line.partition(b'=')
        if not eq or not key or b'\0' in line or not line.isascii():
            raise ValueError('bad NVRAM entry')
        if key==b'macaddr': continue  # never use distributed sample MAC
        pairs.append(line)
    if not {b'boardtype=0x6e4',b'devid=0x43ab'}.issubset(pairs):
        raise ValueError('not Pi 4 Model B NVRAM')
    if not any(x.startswith(b'boardrev=') for x in pairs):
        raise ValueError('no board revision')
    data=b'\0'.join(pairs)+b'\0\0'
    data+=bytes(-len(data)%4)
    if len(data)>64000: raise ValueError('NVRAM too large')
    words=len(data)//4
    return data+struct.pack('<HH',words,words^65535)

def prepare(src,dst):
    fw=(src/'brcmfmac43455-sdio.bin').read_bytes()
    clm=(src/'brcmfmac43455-sdio.clm_blob').read_bytes()
    nv=pack((src/'brcmfmac43455-sdio.raspberrypi,4-model-b.txt').read_bytes())
    if not clm.startswith(b'BLOB') or b'43455c0' not in fw or len(fw)>1024*1024:
        raise ValueError('invalid firmware family or CLM header')
    dst.mkdir(mode=0o700,parents=True,exist_ok=True)
    for name,payload in [('fw',fw),('nvram',nv),('clm',clm)]:
        path=dst/name
        path.write_bytes(payload)
        print(name,len(payload),hashlib.sha256(payload).hexdigest())
if __name__=='__main__':
    prepare(Path(sys.argv[1]),Path(sys.argv[2]))
