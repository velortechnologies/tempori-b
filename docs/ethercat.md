# EtherCAT transport v1 (Pi 4 devfs)

> **Before entering OP for the first time**, confirm that an engineer is physically
> present at the red emergency stop button and ready to press it immediately.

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
SM per direction per station, one free FMMU per nonempty range. By default no overlap,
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

## Chain SDK preview (supersedes offline-only status; not a production release)

The single-TGZD bench ABI above is independent. The chain ABI is available
through Ethercat on the same exclusive session; it is not started by boot or
by ecat-ctl cycle. No chain OP permission exists in the Pi build. A qualified
OP path is exercised only by the synthetic transport. SAFE-OP and a zero
output image are not safety interlocks. Do not commission on powered machinery.

Use an isolated, independently inhibited test bus. Preconfigure PRE-OP.
Pass start_chain(&expected, period_ns, sync0) an ordered list of Expected:
exact vendor/product/revision/serial (no wildcards), SM2 output and SM3 input
byte counts and known LRW support. 1..16 CoE nodes, 250000..10000000 ns,
combined image <=1486 bytes. No bit-level, multi-SM, arbitrary PDO reassignment
or branched DC support. SII/CoE must describe the active assignment. The
existing TGZD 44/32 mismatch must fail validation. Require unused FMMUs.
On an explicit INIT -> PRE-OP transition the master clears each reported
FMMU slot (maximum 16) with per-station writes and readback before setting
up mailboxes. This requires exclusive bus ownership. A station already in
PRE-OP is not reset; active mappings there still fail preflight (22).

start_chain_with_overlap(&expected, period_ns, sync0, true) sets CONFIG
byte 6 to 1. This opt-in layout requires symmetric nonempty Rx/Tx sizes
and LRW support throughout. For each station both FMMUs start at the
same logical address. Issue one LRW per station, checking WKC 3 before
advancing. The existing two-counter header reports [sum, 0] in this mode;
fault_position identifies a failed LRW. Host image offsets are unchanged.
The TGZD bench uses this layout (40 bytes on wire, 80 in the host image).
A two-drive model is tested; hardware validation remains outstanding.

SM/FMMU programming changes live ESC state. Partial preparation is not
transactional. A rejected preflight makes no AL transition. After configuration
starts, failure or stop requests broadcast INIT, verifies each AL status and
attempts cleanup; re-read actual state before any new commissioning.

chain_snapshot(&mut image) takes exactly outputs + inputs bytes, all outputs
first, then inputs in station order. The returned ChainStatus carries sequence,
monotonic ns, maximum dispatch lateness, actual and expected counters in
datagram order (unused entries zero). Coherent via synchronous IPC and the
existing SHM page, not a lock-free mapping. chain_publish(&outputs) replaces
the pending image for the next cycle, exact length, zeros only in SAFE-OP.
Publish within 50 ms, or read snapshots within 50 ms on input-only chains.
chain_status() does not renew the lease. stop_chain() requests INIT. Faults
invalidate the image; no automatic restart. safe_confirmed denotes observed
INIT on all expected positions only, NOT physical safety or cleanup success.
A disconnected bus may never receive the request. No guarantee on process
death, blocked hardware or missed deadlines. Watchdog verification for OP
checks existing SM timeout and status, not configuration of hardware STO.

Faults: 5 WKC, 6 timeout, 17 lease/session, 19 AL, 20 topology, 21 identity,
22 capacity, 23 SM, 25 FMMU, 26 DC, 27 missed cycle, 28 watchdog,
29 INIT not confirmed. Position is a diagnostic hint. Sequence advances only
on complete cycles. Wire index wraps at 256; no protection against replay
with an identical header after wrap. Dedicated physical link required.

SYNC0 experimental: line on ports 0/1, all clocks 64-bit, first station
reference, latched delays, offsets and ARMW updates. Require four consecutive
difference samples <=1000 ns; monitor every cycle. Does not phase-lock the
host scheduler. Verify actual pulses, oscillator convergence, cable asymmetry
and WKC against target ESCs before use. No SYNC1.
sdo_upload / sdo_download support <=1024 bytes including segmented CoE
(normal, known length; no Complete Access). Single request deadline 1.5 s;
errors may follow partial writes. No concurrent mailbox during cyclic mode.

Reproduce: cargo test --offline --release -p tempori --lib ec_sim
and ./run-bird --pi4-ramfs smp=4 user=devfs drivers=header. The simulator feeds
GENET frame buffers to the daemon code with a synthetic clock. It exercises
50000 LRW and 50000 split cycles with 16 devices, not physical jitter or
real DMA. Verify the release gates above on a mixed physical chain before OP.
Protocol references:
https://github.com/OpenEtherCATsociety/SOEM/blob/master/src/ec_coe.c
https://github.com/OpenEtherCATsociety/SOEM/blob/master/src/ec_dc.c
https://infosys.beckhoff.com/content/1033/ej2564/1036979339.html

## Sequence-bound output and CSP commissioning model

`chain_publish_for(&snapshot, bytes)` uses CHAIN_PUT_FOR (0x97). The prefix is
sequence and completion timestamp (two little-endian u64). Exactly one update
is accepted per sample, before the next tick. First acceptance selects strict
mode until shutdown. No unsequenced updates after that. Late/duplicate updates
return 30 without extending the lease. A missed strict update faults the next
tick before a repeated process image can be sent. This is not a guaranteed
physical stop: a lost bus may leave the last output on a slave. Check the
shutdown result, AL state and independent machine protections separately.

`tempori-cia402` decodes status and tracks one bounded session, without automatic
reset/re-arm. `tempori-tgz::motion` is a single-station, single-LRW (WKC 3)
TGZD CSP controller for simulated development. Only axis 1; axis 2 outputs
are zero. Axis::exchange requires an existing qualified operational session,
fresh samples, verified metadata, and limits in encoder counts. The caller
owns scheduling, device/profile validation, and final chain shutdown. Failure
latches and reports both controller fault and attempted transport shutdown.
The step limiter is not a trajectory planner. There is no physical safety claim.

`motor-demo` is offline, has no bus access and accepts no live enable command.
In the Pi devfs RAMFS or with TEMPORI_MOTOR_SIM=1 ./run-bird smp=3 user=bsh:

    motor-demo status 0x1237
    motor-demo sim 772832 772712

Host: cargo run --locked -p motor-demo -- sim 772832 772712
ARM64: python3 scripts/motor-smoke.py
Frame simulator: cargo test --locked -p tempori --lib tgzd_chain_to_csp

The simulated station consumes mapped bytes, not real motor physics.
Hardware chain OP remains unqualified. Existing legacy Native bench code
and fixed-layout detection remain separate from this new controller.
Before live commissioning: independent motion inhibit, verify actual
drive state and watchdog behavior, qualify timing and fault response on
the target, then local supervised commissioning. No automatic OP on boot.

### Demo family policy

The hardware demo (set-csp, check-csp, stroke) requires the exact CoE
0x1008:00 family name TGZD (54 47 5A 44; optional trailing NUL).
No prefix matching. A mismatch fails with 33; read errors also block
the request. SII vendor/product/revision (0x666/9/10) and the CSP
assignments 0x1701/0x1B01 are checked separately. The family name
does not identify the power rating, encoder scale or individual unit.

For set-csp and check-csp, HW Enable (native bit 1) may be on or off.
Power stage (bit 0) and SW Enable (bit 2) must both be off on both axes.
These bits do not verify independent motion inhibition. Stroke still requires
axis 1 HW Enable. Full configure_pass with remapping retains its HW-off guard.

### Explicit mode selection, Pi devfs shell only
The exact shell command `motor-demo set-csp` is a commissioning operation,
not part of the offline simulation. devinit runs /sbin/motor-mode via
the existing exclusive client handshake on ethercat0. Requires independent
motion inhibition, no encoder reader, PRE-OP, one matching TGZD, D-Mode 3
and 1701/1b01 assignments. Checks both native axis guards. SDO writes on mismatch:
axis 1 0x6060:00 = 8, shared 0x2010:00 = 2000 us, axis 1 interpolation
0x60C2:01/:02 = 200, -5 (2 ms). Equivalent interpolation encodings are
accepted. Verifies both timing objects and requested/displayed modes.
check-csp and stroke require 2 ms and never rewrite the period. A failed readback is not a rollback. No retries, AL
transitions, remapping, control word, movement, or flash save.

## TGZD commissioning backend (not hardware qualified)

The offline binary stays offline. The devfs shell also dispatches two
separate subcommands through devinit and /sbin/motor-bench. Only the
supervisor can select this dedicated session on ethercat0. There is no
raw setpoint interface. The local shell is trusted; a forwarded console
is NOT proof of physical presence. Keep unattended deployment unarmed.

Position 0x6064 is signed data, including zero. Never gate diagnostics on
a nonzero position. EtherCAT OP does not imply CiA 402 Operation Enabled.
During stroke, PDO 0x6041 NotReady (including 0x0000) may persist through
SAFE-OP. Active or unexpected axes still abort. After confirmed AL OP,
send disabled hold frames only: require eight stable Disabled samples
within 128 cycles, within two counts of the SDO position and first sample.
Timeout reports 34 (0x22); disagreement aborts without enabling. Only
then start the axis state machine from the acquired PDO position.

* check-csp: commissioning with both axes independently inhibited. Requires
  PRE-OP and verified CSP metadata. Programs SM/FMMU and DC, exchanges
  disabled hold images in SAFE-OP and checks the ESC watchdog. It is
  not a passive diagnostic. Never requests OP. Reports 34 if still NotReady at the end of the check.
* stroke: a separate explicit local request.
  Demo policy (userspace/motor-demo/limits.rs) uses the shared 2 ms period
  in timing.rs and allows axis 1 up to 10% of M-Ipeak (100 permille,
  current_limit_1 = 29491, rounded toward less current). Axis 2 stays
  inhibited. This is not a safety-rated current limit. No serial list
  or per-unit configuration is committed. The SII serial read at runtime
  is used for the chain identity check, not authorization. A replacement
  unit of the same model cannot be ruled out by this check.
  Do not commission without validating unit identity, current-limit
  semantics, feedback polarity/scale, actual timing, drive watchdog and
  independent hardware stop on the installed machine. See TG Drives CoE
  object library, 1701/1B01. The software is not an emergency stop.

One station, 40/40, LRW WKC 3, disabled initial axis, fresh absolute
position matched to SDO, bounded warmup, survivor heartbeat per exchange.
Axis 1 requests +5 degrees at 2.5 degrees/s. The demo defines 25 logical
0.2-degree intervals of 80 ms, each interpolated over 40 CSP cycles.
No separate demo sleep drives the bus. At the assumed 1,048,576 counts
per turn, the target advances 14 or 15 counts per cycle, 14,564 total.
Verify this scale on the installed axis before use. After settling it
requests disable and checks feedback. No reset or retry. Loss of peer,
deadline, WKC or state requests INIT on a prepared chain. An unavailable
link can prevent that request reaching the drive. A preflight refusal
before chain ownership leaves the existing state unchanged.

Host frame tests exercise the real transaction loop against synthetic
registers, including aborts. QEMU smoke exercises the offline CLI only.
No physical cycle, interrupt latency, DC phase, torque or stop performance
has been validated by these tests.
