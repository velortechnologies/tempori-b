# Ethernet II + ARP + IPv4 ICMP/UDP Echo on QEMU virt

    ./run smp=3 user=net

This is the continuous profile. The wrapper instantiates a modern
virtio-net-device on virtio-mmio-bus.0 (0x0a000000, SPI16/INTID 48).
Default backend: restricted QEMU user network, not a TAP or LAN bridge.
Guest MAC 52:54:00:12:34:56, IPv4 identity 10.0.2.15, gateway 10.0.2.2.
Look for "virtio-netd: link up, IRQ48" and "netd: gateway ARP learned".
Use Ctrl+A x to quit. For an isolated peer set TEMPORI_NET_SOCKET to a
listening Unix stream socket. Each frame has a big-endian u32 byte count.
A private socket and an independent Python peer are used by test-net.

## Boundaries

* netinit grants exactly one held process Device::Virtio0, starts netd
  on CPU1 and virtio-netd on the highest shared secondary. They also work
  on the same PE. PID generation checks and normal IPC peer rules apply.
* The EL0 driver verifies the device, negotiates VERSION_1 + MAC, manages
  two split virtqueues, acknowledges device interrupts, and handles the
  12-byte virtio header. No offloads, multiqueue or merged RX buffers.
* netd has no device rights. It emits a gateway ARP request, learns the
  gateway from a matching Ethernet/IPv4 ARP reply and answers broadcast
  or locally addressed requests for the guest identity. Frames are padded
  to 60 bytes without FCS. No TCP, DHCP, routing, VLAN,
  cache expiration or authentication. ARP is not an identity guarantee.
* netd answers unicast IPv4 ICMP Echo Requests from other hosts on
  10.0.2.0/24 only. It checks both checksums, lengths, nonzero TTL and
  type/code; no options or fragments. Echo replies go to the sending MAC,
  TTL 64, DF set, ID zero. Echo identifier, sequence and 0..1472 data bytes
  are preserved; input padding is ignored. No outbound ping client.
  Use the isolated test peer below, not host ping through user-mode NAT.
* UDP Echo is built into netd on 10.0.2.15:7007 under the same local-only
  IPv4 policy. The UDP length must match the IP payload exactly. RX accepts
  an omitted IPv4 UDP checksum; otherwise it verifies the pseudo-header
  and datagram. TX always checksums (computed zero becomes 0xffff).
  Echo returns 0..1472 bytes to the source port, excluding zero and 7007
  to avoid invalid replies and same-port echo loops. Except for the SDK port below, other ports are
  silently dropped. This is a test endpoint on an isolated network,
  not a socket API or a service to expose on a public interface.
* The driver owns a nine-page shared packet arena. The first page carries
  the MAC and two 8-entry SPSC descriptor rings. Then come eight RX and
  eight TX slots (2048 bytes each, with 12 bytes reserved headroom). IPC
  carries notifications, not packet contents. Release/acquire publishes
  offsets and lengths. Only a cooperative stack is supported: both sides
  have RW packet access. RX stays posted up to eight deep; processing and
  TX completion are serialized for backpressure, not line-rate throughput.
* The driver separately owns two private SHM pages for available/used
  rings. The kernel alone writes the physical descriptor table; a device
  slot shares its MMIO page with other devices, so register accesses are
  mediated rather than exposing the whole page. No EL0-selected PA, IOVA,
  descriptor chaining, indirect tables or adjacent-register access.
* Kernel virtio broker: SVC 26 op 109 binds owner handles (pool, rings);
  110 reads selected registers, 111 writes permitted values, 112 configures
  a queue, 113 validates (queue, id, length) and resolves a fixed DMA span,
  114 waits for an edge notification (absolute ns), 115 resets and unpins.
  INTID 48 is routed to the leader PE. Used indices, not IRQ counts, are
  authoritative. IRQs may coalesce. Driver exit/fault resets the device
  before SHM cleanup. A failed reset quarantines backing frames and blocks
  future binds until reboot. No live remapping or PCI/IOMMU support.
  This is a fixed QEMU coherent-DMA profile, not a general hardware driver.
  See https://docs.oasis-open.org/virtio/virtio/v1.2/virtio-v1.2.html

## Test profile

    cargo test --locked -p kernel --lib
    cargo test --locked -p tempori --lib
    python3 scripts/net-smoke.py 4

user=nettest requires the byte peer. It deliberately faults a driver with
RX DMA armed, verifies reclamation, starts a fresh driver and stack, and
requires IRQ affinity and final page balance. This is a supervisor test,
not a production watchdog. For each 2/3/8 CPU boot the peer checks the
outgoing gateway request, sends the corresponding reply, injects 6 invalid ARP and
20 rejected ICMP-test and 13 rejected UDP-test frames, and compares
32 ARP, 32 ICMP and 32 UDP replies byte-for-byte, including bursts of
eight. The 8-CPU case mixes shared, isolated, dedicated and bare roles.

## UDP socket SDK v3

The net profile starts a third EL0 child, /sbin/udpd, on CPU1. Replace
userspace/udpd/main.rs for another client. netinit selects netd as its
only non-root IPC peer (second startup word). In the trusted startup code:

```rust
use tempori::socket::{UdpSocket, HOST, PORT, MAX};
let mut socket = unsafe { UdpSocket::bind(stack, PORT, u64::MAX) }?;
socket.send_to(b"pi", (HOST, 9000))?;
let mut buf = [0; MAX];
let (n, from) = socket.recv_from(&mut buf, deadline)?;
```

One provisioned single-threaded application per netd instance, up to 64 bindings. Bind a
nonzero port except DHCP 67/68 and internal echo 7007. The example uses
7026 on wired profiles and 17026 on Wi-Fi. Its echo loop ignores senders
on 7, 7007, 7026 and 17026; this is not an SDK restriction.
QEMU and Wi-Fi can address on-link unicast peers in the local /24.
No DNS or off-subnet routing. The Pi wired lab profile retains its fixed
peer filter. The supervisor supplies the stack PID, not a radio handle.
Call unsafe bind once; stack must keep the mapping alive. Add sockets via
`let other = socket.bind_more(0)?;` (0 assigns a free ephemeral port,
inspect with local_port). Duplicate/full returns 2. Bindings last until
process exit, not Drop. UdpSocket::poll(&[&socket, &other], deadline)
returns the first readable index; try_recv_from returns 2 if empty. netinit stops and reaps
the app before allowing netd to exit on normal test shutdown.

netd grants 33 RW pages, not the DMA pool. One TX slot shared by all
bindings (busy returns 2), 64 independent single-datagram RX slots, atomic bytes and a release/acquire IPv4 + port + length word.
The stack bounds-checks the untrusted metadata and checks local subnet and
port policy. An IPC word wakes the receiver. A full RX slot drops
new traffic. recv_from takes an absolute monotonic ns deadline (6 timeout);
short buffer consumes the packet (3). send_to returns the queued length,
not delivery; 2 busy, 3 bad length/port, 8 disallowed IP. One cached peer (30 s) and one pending ARP query
(1 s); unresolved traffic may be dropped. No retry guarantee.

On QEMU, RX uses IRQ48. TX is event-driven: the application sends a word after
publishing; netd waits on both PID lanes, then signals the driver (bit 2).
The driver waits for signal or IRQ48 with no periodic deadline. Learning
the gateway also triggers a TX check to drain pre-ARP data. The demo echoes permitted datagrams;
only nettest initiates a probe. scripts/net-smoke.py checks timeout,
two unsolicited sends to distinct peers then 16 application replies across two local ports and two peers including 0 and 1472 bytes,
alongside the original 96 responses. Isolated QEMU test network only.
