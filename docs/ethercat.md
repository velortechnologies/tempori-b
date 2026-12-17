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
PHY setup code with broadcom-genet, not a process or IP stack. The driver registers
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

## Cyclic bench extension (supersedes the v2 OP restriction above)

The only path to AL OP is a live session on a single TGZD matching the
fixed identity and native assignments. No unowned state op command.
Prepare with ecat-ctl state preop then ecat-ctl state safeop.
ecat-ctl cycle runs a bounded test, cycle expire deliberately withholds
publication, cycle detach exits without stopping. Check status and return
to INIT after testing. No commands to enable a power stage.
Use only on an isolated bench with independent hardware safety measures.
A software timeout is not STO. Neither a stalled driver nor link loss can
guarantee delivery of a stop command.

Ethercat::start_cycle(), snapshot(), publish(&[u8;44]), stop_cycle().
One registered client. The daemon owns timing; IPC snapshots include
sequence, monotonic timestamp, missed count, both measured WKC, byte count,
inputs and commanded outputs. Service time target 2 ms, publication lease
50 ms. An active session excludes management and SDO traffic. SM2/3 are
accessed physically (APRD/APWR); no FMMU, DC, generic motion or hard RT claim.
The 44-byte documented layout allows only setpoint bytes; control and
current fields remain zero. This Pi bench read back 32/32 after SAFE-OP
despite 44/44 configuration. Only zero output is accepted on this variant,
unused snapshot bytes are padded. Do not infer motion layout from length.
See https://tgd-hw.github.io/tgmanGH/en/Manual/CZ/SW/COEFW/md/objects.html
and https://tgd-hw.github.io/tgmanGH/en/Manual/CZ/SW/STDFW/md/packet.html

Physical Pi 4: 251 cycles, WKC 1/1, missed 0 in one short test. Normal
stop, lease expiry and client exit each verified back at AL=4 code=0.
Final AL=1 code=0. SDO download packet tests only, not hardware writes.

## Multi-station master: offline planning, not live OP

tempori::ethercat::plan::Plan takes verified station descriptions in physical
order. It packs outputs then inputs into disjoint byte ranges, one contiguous
SM per direction per station, one free FMMU per nonempty range. No overlap,
bit offsets, or splitting one SM across datagrams. LRW requires all mapped
stations to support it; otherwise use LWR then LRD. WKC per datagram:
LRW reads +1, writes +2; separate LRD/LWR +1 per participating station.
Reference: https://infosys.beckhoff.com/content/1033/tc3_io_intro/1446515467.html
A caller must match frame index, logical address, length, cycle and deadline
before checking ordered counters. Never publish incomplete cycles as fresh.
The plan is not a device configuration or a guarantee of OP readiness.

Release gates (open):
1. Validate identity/order, actual SM assignments, FMMU resources and limits.
   Program and read back mappings before enabling cyclic traffic.
2. Integrate with daemon, bounded buffers and coherent SHM snapshots.
   Keep the TGZD bench path separate. Validate every station's AL status.
3. Exercise missing, delayed, stale, reordered frames, short/extra WKC,
   device removal, client loss and explicit re-commissioning without auto-enable.
4. Qualify watchdogs and DC where required, measure worst-case cycle timing
   under contention and soak on a physical mixed chain. Record hardware,
   firmware, topology, supported cycle periods and acceptance thresholds.
