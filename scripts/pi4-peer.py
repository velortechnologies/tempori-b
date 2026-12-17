"""Run inside the dedicated Ethernet peer namespace, not on the host LAN."""
import os
import socket
import subprocess

def main():
    dst = "198.18.0.15"
    for size in (56, 214, 215, 1472):
        subprocess.run(["ping", "-M", "do", "-s", str(size), "-q", "-c", "16",
                        "-i", ".04", "-W", "1", dst], check=True)
    for port in (7007, 7026):
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
            sock.bind(("198.18.0.2", 0))
            sock.connect((dst, port))
            sock.settimeout(1)
            for size in (0, 1, 7, 214, 215, 512, 1471, 1472) * 4:
                data = os.urandom(size)
                sock.send(data)
                if sock.recv(1600) != data:
                    raise RuntimeError(f"mismatch port={port} size={size}")
            print(f"UDP {port}: 32 verified")

if __name__ == "__main__":
    main()
