# Raspberry Pi 4 Model B rev 1.5 (BCM2711)

EL1 bring-up. Build with the project's AArch64 toolchain:

    RTOS_BOARD=rpi4 cargo build -p kernel --features smp --release --target aarch64-unknown-none-softfloat
    aarch64-linux-gnu-objcopy -O binary target/aarch64-unknown-none-softfloat/release/kernel bird4.img

FAT boot files: bird4.img plus start4.elf, fixup4.dat and bcm2711-rpi-4-b.dtb
from raspberrypi/firmware 65b6a5a78b5b8e9e9f1832ade0bb8749bca72c98 (boot/).
cmdline.txt: mode=regular. Tested config.txt:

    [all]
    arm_64bit=1
    enable_uart=1
    uart_2ndstage=1
    init_uart_clock=48000000
    gpio=14-15=a0
    enable_gic=1
    kernel=bird4.img
    kernel_address=0x80000
    auto_initramfs=0
    device_tree_address=0x800000
    initramfs bird.tar 0x1000000

Build the matching RAMFS from the repository root:

    ./run-bird --pi4-ramfs smp=4 isolated=2 bare=3 barejob=3:/sbin/bareio user=bsh

Place target/bird.tar next to bird4.img. Put the arguments following
--pi4-ramfs in cmdline.txt (single line), replacing mode=regular above.
Use this DTB placement even for kernel-only boots: the initial identity map
covers 32 MiB. Keep kernel + stacks below 8 MiB and initrd below 32 MiB.
The allocator currently uses at most the first 128 MiB of the low bank.
No hotplug; BCM2711 firmware spin table (0xe0, 0xe8, 0xf0), GIC-400,
PL011 GPIO14/15 115200 8N1. Wait for bsh> before typing another command;
a long uninterrupted paste lost input bytes during service calls.

Physical validation (different profiles, rebuild RAMFS when changing apps):

* mode=test-scheduler: PPI30 rising, A/B sleep + wake, no SVC timer polling.
* mode=test-mmu-b mm=probe: high page, private words, expected abort recovered.
* smp=3 user=heap mm=probe: four jobs reclaimed.
* smp=4 isolated=2 dedicated=3 user=bsh: affinity, quiet dedicated interval,
  targeted SGI and 256 ping-pongs per peer.
* Above bare profile: barectl restart 3, running state and rising heartbeat
  under /bird/sys/bare/3; /bird/proc/self/status and /etc/hostname via vfsd.

No Pi peripheral drivers beyond the boot console, no RT latency qualification.

## Header v1: GPIO and I2C1 (physical test profile)

Use the SMP build and firmware layout above, adding core_freq=250 and
core_freq_min=250 to config.txt. Build the matching tar:

    ./run-bird --pi4-ramfs smp=4 dynroot=/sbin/ioinit drivers=header

cmdline.txt: smp=4 dynroot=/sbin/ioinit drivers=header

This is a finite test, not the shell profile. Use ONLY with BCM17 wired
directly to BCM27 (no other drivers), BCM22 tied high at 3.3 V, and
the bench IMU at 0x6a on BCM2/3. The test actively drives BCM17 after
checking pull propagation. Do not attach IMU interrupt outputs to 17/27.
Restore the bsh arguments AND rebuild its tar to return to the shell.

ioinit (PID 0, CPU1) launches held children, grants an exclusive header
device using grant(pid,Device::Gpio) or grant(pid,Device::I2c1), then
resumes them. gpiod (CPU2) and i2cd (CPU3) serve supervisor requests over
numeric IPC. Only the opted-in supervisor can grant. SVC 126 grants;
127 and 128 mediate restricted GPIO fields and BSC1 words respectively.
No physical-address API. On exit, release the lease, return 17/27 to
inputs or disable BSC1 and return 2/3 to inputs. The grant is for a
controller, not individual I2C addresses. Hardware reference:
https://datasheets.raspberrypi.com/bcm2711/bcm2711-peripherals.pdf

Example in the supervisor after both drivers have started:

    use tempori::header::{Gpio, Pull, I2c};
    let mut gpio = Gpio::new(gpio_pid);
    gpio.input(22, Pull::Down)?;
    let high = gpio.read(22)?;
    let mut bus = I2c::new(i2c_pid);
    let mut id = [0u8; 1];
    bus.read_reg(0x6a, 0x0f, &mut id)?;

Only 17 may be driven; 17, 22 and 27 support input and pulls. I2C is
polled, nominal 100 kHz (250 MHz / 2500), 7-bit 0x08..0x77, at most
6 TX or 7 RX bytes per IPC word. read_reg uses STOP then START, not
repeated START. No IRQ, DMA, or stuck-bus recovery. 20 ms per phase;
100 ms receive timeout. Errors include 3 invalid, 6 timeout, 8 denied,
10 NACK and 11 short read. Use one client handle per PID, serialized;
restart the driver with a fresh PID after a lost reply.

Physical UART: 22 high with pull-down, bidirectional weak pulls,
32 output changes sampled on 27, 16 WHO_AM_I=0x6b replies before
and 16 after killing and replacing i2cd, stale grant rejected.

## Devfs + I2C (interactive)

Use the same 250 MHz core clock settings and firmware layout as the header
test above. Build SMP, then build the tar with:

    ./run-bird --pi4-ramfs smp=4 user=devfs drivers=header

cmdline.txt: smp=4 user=devfs drivers=header

This is a distinct four-shared-CPU profile. No GPIO loopback is needed.
CPU0 runs the shell and vfsd, CPU1 devinit, CPU2 imuread on demand,
CPU3 i2cd. The physical controller is BSC1 on BCM2/3 regardless of ID.
devinit launches i2cd with -i 0 by default. Launch encodes the exact
short argument as a zero-padded little-endian word; zero retains the legacy
ioinit test protocol. This is not a general argv implementation.

    ls /bird/dev
    imu
    restart i2cd -i 1
    ls /bird/dev
    imu
    restart i2cd -i 0
    imu

Expect i2c0 and WHO_AM_I=0x6b with the lab sensor, then i2c1 and
unavailable (imuread deliberately opens i2c0), then success again.
start i2cd -i 0 refuses a duplicate. IDs are decimal 0..9.
The imu command launches /sbin/imuread; this is a fresh scheduled
client, not a sensor read by the shell. Its argument carries no driver PID.

    let mut bus = tempori::header::I2c::open("/bird/dev/i2c0")?;
    let mut id = [0];
    bus.read_reg(0x6a, 0x0f, &mut id)?;

v1: one controller and one serialized, authorized client per launch.
The client opens once and exits to release its channel. Restart requires
a new open by a new client. GPIO and network are not registered here.

## Header IRQ v2 (supersedes polling above)
The devfs profile now also registers /bird/dev/gpio0. Only use gpiotest
with GPIO17 wired to GPIO27, no other drivers attached, and GPIO22 high.
It checks both pull directions before driving 17, then verifies 16 rising
and 16 falling interrupts on 27. wait_edge is one-shot (20 ms).
The imu command runs a single-shot imud process, checking ID 0x6b on
0x6a, enabling XL and gyro temporarily, printing signed raw XYZ samples,
and restoring CTRL1..3 on normal completion. Interrupts 145/149 are
masked on delivery. Combined transfers use TXW then read START and DONE;
the SDK retains its 6/7 byte limits. Recovery releases SDA/SCL, uses at
most nine open-drain clocks and fails on held SCL. Physical checks cover
normal sampling and restart, not stuck lines or waveform timing.

## GENET v5 lab profile (Pi 4 only)

Build the same devfs image as above; start net in bsh launches broadcom-genet,
netd and udpd. Startup acknowledgement is asynchronous. Wait for PHY,
DMA, first RX, gateway ARP and IRQ wake on UART. No DHCP or routing.
The lab peer is selected by unicast MAC, not authenticated. Only for a
trusted bench. Set up an isolated Linux test peer **before** start net:

    ip netns add birdtest4
    ip link add link "$LAB_NIC" name birdpeer0 address 02:54:42:04:00:02 type macvlan mode bridge
    ip link set birdpeer0 netns birdtest4
    ip -n birdtest4 addr add 198.18.0.2/24 dev birdpeer0
    ip -n birdtest4 link set birdpeer0 up
    ip -n birdtest4 neigh replace 198.18.0.15 lladdr 02:54:42:04:00:0f dev birdpeer0 nud permanent
    # after start net:
    ip netns exec birdtest4 python3 scripts/pi4-peer.py
    # only if you created this namespace:
    ip netns del birdtest4

Check ping loss summaries, not only exit status. Check gpiotest and imu
during traffic. Port 7007 echoes in netd; 7026 uses the application SDK.
Pi ARM GIC INTID 189 (SPI 157). External PHY 1, rgmii-rxid, full duplex.
Kernel owns bounded DMA ring programming, cache maintenance and copies:
16 x 2048 per direction, 64 KiB pinned static storage, one TX slot kept
free. The EL0 driver owns PHY setup, service and queue exchange with netd.
The device cannot be re-granted for DMA after failure until reboot.
No hot reset, unplug recovery, throughput or RT guarantees. This is not
the QEMU zero-copy transport. Frames up to 1514 use a separate checked
two-page private copy; normal syscall payloads remain capped at 256.

## Wi-Fi bring-up: SDIO and optional firmware probe (Pi 4 Model B rev 1.5)

The Pi 4 devfs image includes an opt-in wifiprobe command. It launches
a held cyw43455 with the dedicated Arasan capability; no automatic radio
probe and no Ethernet start. The probe cycles WL_ON, sets alternate
function 3 on GPIO34..39 and reads OCR and ChipCommon over CMD52/53.
No boot eMMC2 access. Use only on an isolated bench with motion inhibited.
Default build identifies the chip only. No association, secrets or motor control.

For a matching local Pi 4 Model B firmware set, prepare assets separately:
python3 scripts/pi4-wifi-assets.py /path/to/firmware/brcm target/pi4-wifi
The generated files are not tracked or included in the probe. Resolve
the device MAC before enabling networking.

For the local firmware test only, set BIRD_WIFI_ASSETS="$PWD/target/pi4-wifi"
when invoking ./run-bird --pi4-ramfs smp=4 user=devfs drivers=header.
This embeds local FW and packed NVRAM in cyw43455; do not redistribute
the resulting RAMFS. CLM is staged separately and not loaded yet.
Physical UART: OCR 30ffff00, chip 15264345, EROM 1810a000,
CR4 18002000, SDIO 18004000, TCM size c8000. Verified byte readback
before CR4 release, F2 ready 00040008 and SDPCM cur_etheraddr reply.
The test rejects known placeholder addresses but cannot prove uniqueness.
It exits after probing; this is not yet a network interface.

Warm restart is **not reliable**. On the bench the cold probe returned
firmware-ready 00040008 and a valid control reply. Three immediate
relaunches failed with 0x2c (zero TCM), 0x0e (zero chip ID), 0x29
(chip ID returned instead of EROM pointer), even with host reset and
longer WL_ON timings. Do not treat successful enumeration as association.
Check F1 window readback, controller timing and fresh F2 state before join.

Pending bench validation: guard non-FIFO identification writes by 20 us
and check SDHCI ARG1 before issuing a slow-clock command (error 0x3d).
Read back all three F1 backplane window bytes before CMD53 (0x3e on
mismatch). These checks do not retry writes. Compare cold probe and
three consecutive relaunches, including the control reply on each.

Read-only EtherCAT bench check (Pi devfs, dedicated direct cable):
use ecprobe instead of start net, once per boot (GENET DMA quarantine).
ecprobe now asks ethercatd for eight BRD reads of AL Status 0x0130, no state writes,
PDOs or motor commands. Pi 4: PHY 100 full, 8/8 WKC=1 AL=0001.
Current service and SDK: see ethercat.md; standalone GENET probe superseded.

Update: on this BCM4345 revision a one-word skew after warm restart
was visible via alternating ChipCommon/EROM reads. A single conditional
FIFO read and two matching ID/EROM pairs precede upload. Handle DEVREADY
and pending FIFO data even without a new frame indication. Local builds
also embed CLM (not for distribution). Cold + three warm probes passed
including readback, MAC and clmload_status=0. No association in wifiprobe.

### Wi-Fi join bench test (private firmware build only)

wifijoin starts the Wi-Fi interface (supersedes the transient join test).
Set BIRD_WIFI_SSID when building the RAMFS (1–32 UTF-8 bytes, WPA2 PSK AES).
Without it, joining is disabled. The SSID is embedded in the driver; never embed a key.
Wait for PMK ready,
then supply 64 hexadecimal digits representing the derived PMK and LF
over trusted physical UART without echo. Never put this credential in
bootargs, logs, the image, source or a command line. The key passes
in RAM through bsh, devinit and IPC; this is not secure storage or
a guarantee of complete memory erasure. The command dispatches
asynchronously; require cyw43455: WPA2 keyed, not just a shell prompt.
Two joins on Pi 4 reported AUTH/ASSOC/LINK status 0 and PSK_SUP 6.
Current build: cyw43455 on CPU3 stays up after PSK_SUP and shares an Ethernet
link pool with a separate netd (mode 4, CPU1). No GENET ownership.
The supervisor reaps the group on Wi-Fi driver or stack failure. The firmware remains local;
repeat wifijoin after reboot. Credentials are not persisted.

SDPCM channel 2 / BCDC v2, polled F2 FIFO, one outstanding packet.
Separate EL0 /sbin/dhcpd (client, not a DHCP server) handles DHCP
discovery, offers and requests. It has a PID lane to netd, one private
shared page, no device grant, no driver packet pool or PMK. It sends
READY after receiving the mapping. netd forwards only DHCP candidates,
checks the outgoing frame envelope and installs the validated IPv4 prefix and optional router.
It keeps the expiry locally if dhcpd exits; no automatic client respawn.
The static broadcom-genet profile does not launch dhcpd. Names identify
driver families, not a runtime device enumeration mechanism.

netd answers local ARP and ICMP Echo and serves the same UDP SDK as
wired netd. With a /24 lease the demo udpd echoes on UDP 17026.
Bench: 56/56 over Wi-Fi from two source ports, 0 to 1472 bytes.
The same netd can also serve eth0. See network.md for routing and UDP limits.
After five attempts discovery starts again. T1 unicast renewal and T2 broadcast rebinding are described in network.md.
A firmware LINK-down indication starts up to three reassociation attempts
using the firmware supplicant, followed by fresh DHCP. Loss detection
without a firmware indication and real AP interruption are unverified.
This is bench support, not a production or RT transport.

### TGZD native read-only preview

With Wi-Fi joined, ethercatd -i 0 running, and the TGZD already in SAFE-OP,
run encoder. Send enc followed by LF to UDP 17026. encoder stop releases
the exclusive EtherCAT client; stale samples (>250 ms) yield unavailable.
The network process has a read-only grant to the snapshot. No UDP drive
command. The encoder process requests only input (0x8a, 45 bytes);
checks include identity, mapping, SM, AL status and WKC. No output PDO,
enable or OP request. Sequence restarts with each reader.
Raw signed LE words at offsets 0/8 are provisional: observed 32 bytes
vs 44 in vendor native TPDO description. No calibrated units or verified
axis assignment. SAFE-OP is not physical energy isolation.
