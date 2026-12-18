# IPC capabilities v1 (scheduled AArch64 EL0, QEMU virt)

Run `./run-bird smp=3 user=caps` or `just test-caps`. The launcher installs
/sbin/capd in RAMFS alongside init. Only user=caps includes /sbin/captest.
The synchronous shell is not the scheduled ABI: do not launch capd from bsh.

## Trust and policy

No issuer by default. For scheduled job lists, trusted boot option
`caproot=0` gives job 0 sole issue/revoke authority, regardless of filename.
Use job 0 = /sbin/capd, job 1 = client, job 2 = service with static
`grant=1:0 grant=0:1`. The demo also uses 2:1 for test acknowledgements.
Never give a static grant on a path that must require a revocable handle:
legacy grants remain independent, with separate queues.

The first capd policy accepts only task 1 on its bootstrap IPC channel.
Request 1 issues one delegable send right to task 2; 2 revokes it.
Reply is the handle, 1 for revoked, or 0 for refusal. Only the demo
recognizes 3 (end test). Client exit or control failure ends the service.
The daemon is not on the data path. No manifests or restart yet.

## tempori::caps and SVC 26

x8 op; result x0, status x1 (0 success, 1 empty, 2 busy, 4 exited,
8 denied/invalid). Caller identity comes from the scheduler.

* 40 issue(owner, destination, allow_copy), returns handle.
* 41 revoke(handle), invalidates all copies.
* 42 send(handle, word), nonblocking one u64 per ordered pair.
* 43 try_recv(source), polls the caller's own inbox, returns word.
* 44 copy_send(handle, recipient), adds send-only authority. Communicate
  the number separately; knowledge of it alone grants nothing.

16 atomic slots, four static task IDs. O(1) use, bounded scan on issue.
Generation exhaustion retires a slot. No ID reuse: dynamic processes will
require per-task generation binding or cleanup before recycling IDs.
Issuer exit disables the table. Revocation stops subsequent checks, not
operations already authorized or words already queued. No WCET claim.
This is not yet a capability system for memory, devices or task control.
