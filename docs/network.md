# Ethernet II + ARP + IPv4 ICMP/UDP Echo on QEMU virt

    ./run-bird smp=3 user=net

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
  to 60 bytes without FCS. No VLAN or authentication. ARP is not an identity guarantee.
* netd answers unicast IPv4 ICMP Echo Requests from other hosts on
  10.0.2.0/24 only. It checks both checksums, lengths, nonzero TTL and
  type/code; no options or fragments. Echo replies go to the sending MAC,
  TTL 64, DF set, ID zero. Echo identifier, sequence and 0..1472 data bytes
  are preserved; input padding is ignored.
  Use the isolated test peer below, not host ping through user-mode NAT.
* UDP Echo is built into netd on 10.0.2.15:7007 under the same profile-specific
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


## IPv4 management and UDP SDK v4 (supersedes fixed-peer examples)

One netd waits on two driver PID lanes. eth0 uses VirtIO or the Pi
GENET lab profile; wlan0 uses cyw43455. The Pi supervisor attaches
the second driver to the same stack. EtherCAT excludes GENET from IP.
Do not start IP on a cable connected to industrial equipment.
No forwarding between interfaces. No IPv6.

The console Network::open("/bird/dev/net") API uses the supervisor
bridge, not POSIX file writes. Only PID 0 forwards binary configuration
requests; vfsd has read-only queries. The interface nodes are presence
indicators. Scheduled UDP clients receive stack PID + SHM from their
supervisor, not administrative access. Read /bird/sys/net/{addr,link,
route,neigh}; these are independent live samples, not atomic snapshots.

    ip link
    ip addr
    ip route
    ip neigh
    ip addr replace 192.168.10.2/24 dev eth0
    ip route add default via 192.168.10.1 dev eth0
    ip route del default dev eth0
    ip addr auto dev eth0

One IPv4 address per device; add and replace both set it. auto restores
the wired lab default or restarts wireless DHCP. Prefixes /1 through /30.
Eight static gateway routes, unique canonical prefixes /0 through /32.
Longest prefix wins; connected wins same-prefix ties, static default beats
DHCP default. Gateways must be directly reachable. No persistence.
Per-interface ARP cache: eight entries, 30 s, one pending query (1 s).
Separate dhcpd supplies address, contiguous subnet mask, first router and
lease seconds. Expiry, NAK or reported link loss removes DHCP state;
static routes stay configured, skipped if their gateway is unreachable.
DHCP options 58/59 set T1/T2 (defaults 1/2 and 7/8 of the lease;
invalid ordering falls back to both defaults). At T1 the client unicasts
DHCPREQUEST to the server using the last ACK's Ethernet source as next hop.
At T2 it broadcasts and accepts a different server. This assumes a stable
return path, not general relay discovery. The address stays installed
until NAK, expiry or reset. Timer checks use wireless link ticks, including
idle polls. No persistent leases. Driver death may terminate the group.

    let mut a = unsafe { UdpSocket::bind(stack, 8080, deadline)? };
    let mut b = a.bind_more(0)?;
    b.bind_addr([10,90,1,103])?;
    let port = b.local_port();
    b.send_to(b"pi", ([10,90,1,64], 9000))?;
    let ready = UdpSocket::poll(&[&a,&b], deadline)?;
    let (n, from) = if ready==0 { a.try_recv_from(&mut buf)? }
                    else { b.try_recv_from(&mut buf)? };

Four client slots, supervisor-provisioned (two exercised). One thread per
client; 64 bindings per process; ports unique stack-wide, 0 ephemeral,
67/68/7007 reserved. 0.0.0.0 is wildcard. 129 SHM pages per client (516 KiB):
one shared TX slot and a four-datagram FIFO per binding. Full RX drops the
newest arrival. Short reads consume one datagram. Upgrade both ends of
the SHM ABI together. As before, busy returns 2, bad length 3, timeout 6. Max 1472 bytes.
send_to means queued, not delivered; no route or ARP timeout can drop TX.
Keep stack alive during socket use. Explicit close releases one port; process teardown releases the rest.
PID 0 detaches a dead client by full generation PID; the Pi does not
automatically respawn the demo. Demo ports 7026 wired and 17026 Wi-Fi,
test-only second client 18026. Avoid exposing echo profiles publicly.

net-smoke.py uses VirtIO and an EL0 test transport for link two, a
real dhcpd with synthetic /23 replies, silent T1, alternate T2 server and subsequent unicast renewal, client replacement and stale PID
rejection. unified-smoke.py exercises on-wire next-hop MAC with off-link
IP, configuration rejection, sysfs, shell and group restart.

UdpSocket::close(&mut self) sends UNBIND | port to netd and waits for
acknowledgment on the existing control lane. Keep one thread per client
and the stack alive. The server checks its caller-specific registration.
A pending TX from this binding returns busy (2); retry after it drains.
Success drops unread RX and clears the local address. The old handle
reports port zero and rejects data operations (8), but bind_more works
even when this was the last binding. Drop alone does not close a port.
Closing cannot recall a packet already handed to a link.

## Foreground network clients (unified and devfs)

    ping HOST
    nslookup NAME [SERVER]
    nc HOST PORT [TEXT]
    nc -u HOST PORT [TEXT]

These are separate /bin executables. Use a matching kernel and archive.
The kernel authorizes each command by executable identity. The bridge
uses 100 to reset its argument buffer, 108..123 for nibbles, 103..106
for ICMP/DNS/UDP/TCP, 107 for default DNS, 101 for status and 102 for
seven-byte result chunks. PID 0 forwards bounded operations; no device
rights or raw packets are exposed to the shell.

netd/tools.rs advances one active transaction alongside the existing
socket service. The route and local address are pinned; changing them
invalidates a pending request. Timer-driven TCP polling, receive frames
and driver output slots advance the same socket. Each operation has a
five-second limit. UDP and DNS reserve a port while active. ICMP reports
elapsed time including ARP. DNS is IPv4 A only with bounded in-answer
CNAME handling; no TCP fallback, cache, authentication or DNSSEC.
Default server: DHCP option 6 when active, otherwise 10.0.2.3 in QEMU.
The isolated QEMU fixture supplies its own DNS replies.

nc is a one-shot text client, not a terminal. TCP uses
smoltcp 0.13.1 (0BSD, no_std, medium-ip) via userspace/transport.
Outgoing nc uses a private endpoint. No TLS.
No TCP text means a connect check. With text, send one request, close
the transmit side on first reply and wait for peer close. UDP expects
one reply. Up to 250 request bytes subject to shell limits; 1024 reply
bytes, nonprintable output replaced by dots. Do not rely on transaction
IDs or ports as cryptographic randomness.

The first network build needs Cargo registry access or a populated
cache (cargo fetch --locked). run links the locked transport rlib and
reserves a 256 KiB stack for netd. See scripts/active_peer.py, called
from scripts/unified-smoke.py, for deterministic isolated frame tests.

## TCP stream sockets

Use TcpClient::attach or UdpSocket::tcp on a trusted serialized client
mapping. Reserve signal 32 for replies; each RPC waits at most one second.
After a timeout the lane must not be reused. Streams are owned by PID;
netd reclaims exited clients. Use TcpSocket::close to release both the
adapter FD and its endpoint. The FD alone is a readiness adapter.

Bind first, then connect and wait for WRITABLE, or listen and wait for
READABLE before accept. Check ERROR and HANGUP. A short transfer is
normal; Err(2) on send/recv means would block. Retry via bpoll with
an absolute deadline. Shutdown sends FIN but permits further reads.
A nonempty recv buffer with Ok(0) indicates EOF.

The shared pool has eight slots including listeners and draining sockets.
One pending handshake per listener; accept needs a spare slot. RX/TX
capacities are 2048/1024 bytes with 1024-byte RPC chunks. Handshake and
drain deadlines are five seconds. nc -l PORT [TEXT] serves one request
with a 30-second limit. netstat reports TCP/UDP state and ownership.

Run python3 scripts/tcp-smoke.py for the isolated Ethernet peer fixture.
The test-only service in udpd is excluded from normal builds.
