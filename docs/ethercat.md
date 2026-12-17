# EtherCAT transport v1 (Pi 4 devfs)

On a dedicated cable, with motion inhibited:

    start ethercatd -i 0
    ls /dev
    ls /bird/dev
    ecprobe -i 0

One physical GENET port, mutually exclusive with start net. Logical ID 0..9.
The no-argument ecprobe starts instance 0 if necessary, otherwise uses
the registered instance. Do not start a second owner; GENET reinitialization
after driver exit still needs a reboot. The resident service shares GENET
PHY setup code with genetd, not a process or IP stack. The driver registers
only after link and DMA setup. The /dev view projects only EtherCAT nodes
from the same devinit registry as /bird/dev. No persistent PID in the app.

Scheduled EL0 client (see userspace/ecprobe/main.rs):

    let mut ec = unsafe { tempori::ethercat::Ethercat::open("/dev/ethercat0")? };
    let mut al = [0u8; 2];
    let wkc = ec.exchange(7, 0x0130_0000, &mut al)?;

The supervisor must service OPEN and authorize the client. Currently this
is wired for ecprobe; not every process may issue raw bus commands. Treat
access as privileged: it permits writes, not just status queries. One client
process at a time; exit closes its session. Do not unmap or revoke the
session page while using the client. Restart the client on IPC failure.

One datagram per Ethernet frame. Command 1..14, lower 16 address bits
first (ADP then ADO), payload 1..1486 bytes in/out. IPC packs command,
address and length starting at bits 0, 8 and 40. Per-client driver-owned
SHM page: TX offset 0, RX 2048. Response is WKC (zero is valid), or error
in upper 32 bits. 80 ms receive poll limit, 200 ms client wait. No automatic
retries; timeout does not imply a write was not executed. No RT guarantees.
Core does not implement CoE, CiA 402, PDO mapping or drive state machines.

Pi 4 validation: two successive client processes, 16/16 BRD AL Status reads
with WKC=1, AL=1. Wrong ID, duplicate owner and concurrent IP start rejected.
No AL Control or output writes. SDK host tests include frame and path cases.
