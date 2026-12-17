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

Device control v2 via ecat-ctl [-i N] (default 0); positions zero-based.
scan, list, status POS, state, state init|preop|safeop, sdo-read POS IDX SUB,
sdo-write POS IDX SUB HEXBYTES. Integers decimal or 0x-prefixed; write
one to four bytes in wire order, no automatic retries. Expedited CoE only.
Use INIT to acknowledge a transition fault; inspect status on failure.
Multi-device transitions are sequential, not transactional. CLI supervisor
timeout 4 s; large chains may require per-device queries. OP not exposed
by this version. Device ABI restricted to typed commands plus ecprobe BRD.
Only trusted clients: SDO writes can change equipment configuration.
No cyclic outputs. PDO sizes from CoE/SII or exact fixed layout metadata.
TGZD 0666:0009 rev A: PRE-OP and SAFE-OP verified with fixed 1721/1b21
and SM2/3 lengths 44/44, identity SDO matched SII, returned to INIT.
