# Unified boot v1 · QEMU virt

    ./run-bird smp=3 user=unified
    ps
    ls /bird/sys
    cat /bird/sys/drivers/leases
    enable beacon
    start beacon
    restart beacon
    restart net

CPU1 must be shared. CPU0 retains the synchronous bsh and resident vfsd.
The shell and VFS server use boot:1 and boot:2, **not** dynamic PIDs.
The scheduler runs /sbin/init as dynamic PID 0 on CPU1. The RAMFS launcher
packages userspace/unified as init and userspace/manager as procd for
this profile only. Existing boot profiles remain separate regression paths.

vfsd mounts both trees before CPU0 releases the dynamic group. init
starts procd, asks for the boot policy, then grants the NIC to the driver
and wires the network peers. The prompt waits for the three EL0 readiness
messages, not for gateway ARP. No network cable is required. An init error
prints a recovery notice. Ctrl+D drains the service group, reaps children
and verifies page balance on clean shutdown. No persistent storage or
hardware deployment. The console uses a synchronous bounded CPU0 bridge
(5 s spin deadline, one outstanding request). A request that init did not take
before the deadline is withdrawn and never runs. A request that init took can
still finish later: its reply is discarded, and the next request waits for it
inside its own 5 s. The bridge serves requests again after a timeout.
The manager and driver sleep on events. This is not a fully scheduled shell.

## Policy and authority

* The kernel limits each console tool to its own operations by matching
  its immutable RAMFS image, not argv[0]. The shell has no service-control
  grant. Service tools accept a compiled catalogue; IPC carries numeric
  requests, never paths. PID 0 alone starts RAMFS images, kills/reaps
  generations and grants hardware. procd decides enable, start, restart
  and bounded retry policy. There is no global name registry.
* net (aliases netd, udpd, virtio-netd) is enabled at boot. It is one
  restart unit: remove app, stack, NIC, then recreate all three with
  fresh PIDs and grants. beacon is an independent optional EL0 service.
* enable marks the service for supervision in this session; it does not
  start it. The initrd is immutable. Use TEMPORI_ENABLE_BEACON=1 ./run-bird
  smp=3 user=unified to include beacon in the boot policy. No fstab.
  start is idempotent. restart resets the retry counter. Unexpected
  service completion causes up to three recovery attempts if enabled;
  no watchdog for a hung process or procd itself.
* ps asks init for each tracked PID, not an atomic scheduler snapshot.
  /bird/proc is still the separate synchronous session view.
* Runtime bare-client grants are disabled here to avoid races with the
  synchronous lifecycle ABI. Use the dedicated bare test profiles for
  changing images or attaching dynamic clients. Bare CPUs can park.
* The isolated network peer and address limits are unchanged; see network.md.
  The manager bridge is not a remote access protocol.

Run python3 scripts/unified-smoke.py. The optional test fixture injects
one EL0 exception in beacon only in a test build, then checks that its PID
changes while the stack survives. The normal cases check UDP during shell
commands, repeated network restart, status and teardown on 2/3/8 CPUs.
The slow case (argument slow runs it alone) builds init with replies that take
6 s. It checks the next command and the shutdown after each kind of timeout.
