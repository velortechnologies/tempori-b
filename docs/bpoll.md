# bpoll and descriptor inspection

The scheduled EL0 API is in userspace/bpoll.rs. See the [Bird manual](https://atlas.velor.is/tempori-bird/bpoll.html).
Selectors are descriptors, not watchable targets. A process has 16 generation-tagged FD slots and 16 registrations. Close explicitly; process exit also releases the table. The ready list is level-triggered, with round-robin continuation for short output slices. Do not mix a closed adapter with a reused UDP binding.

An interrupt descriptor needs the lease of the device behind the line: 1 VirtIO, 2 UART, 3 GPIO, 4 I2C, 5 network, 6 USB. Lines 3 to 5 are header lines: the Pi 4 has all three, the Zero 2 W has line 4. It stays readable until the driver acknowledges the source. `Fd::console()` is readable while the shell bridge has a request. Only the process that serves the console can create it. The shell can withdraw a request after the event, so call `bootctl::next_until(0)` in a bpoll loop.

Run from the checkout:

    python3 scripts/bpoll-bench.py
    TEMPORI_FD_TEST=1 python3 scripts/unified-smoke.py
    python3 scripts/net-smoke.py
    python3 scripts/bare-link-smoke.py

The benchmark uses a three-CPU QEMU guest. Each case reports 256 monotonic intervals in ns (p50, p99, max). Empty and ready waits include SDK crossings. For the cross-CPU case the worker sleeps 250 us before timestamping and adding to the event counter; the receiver timestamps after wait. This is a handoff measurement, not proof that every iteration blocked or a bound on physical latency.

The optional unified fixture opens /etc/hostname and /etc on PID 0. Check ls /bird/proc/0/fd, readlink and cat on the printed entries. The IDs are generation tagged, not stable across opens. Only the scheduled supervisor opens RAMFS paths. Virtual FD links are resolved by the boot VFS client, not the raw archive loader. Bare queue readiness uses timer rechecks (100 us) only while subscribed; the payload has no notification syscall.
