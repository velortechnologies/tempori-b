"""Pack the Pi 4 storage discovery profile without the destructive fixture client."""
from pathlib import Path
import tarfile
from qemu_zero2w import build_usb_initrd

def main():
    root = Path(__file__).resolve().parents[1]
    out = root / "target" / "pi4-storage"
    out.mkdir(parents=True, exist_ok=True)
    source = build_usb_initrd(root, out, cfgs={"usbinit": "usb_discovery", "usbd": "usb_discovery"})
    image = out / "storage.tar"
    with tarfile.open(source) as src, tarfile.open(image, "w", format=tarfile.USTAR_FORMAT) as dst:
        for name in ("bin", "sbin", "sbin/init", "sbin/usbinit", "sbin/usbd"):
            entry = src.getmember(name)
            dst.addfile(entry, src.extractfile(entry) if entry.isfile() else None)
    print(image)

if __name__ == "__main__":
    main()
