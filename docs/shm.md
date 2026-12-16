# Shared memory v1 · QEMU virt dynamic profile

Each object owns 1–512 consecutive, zeroed 4 KiB frames. Up to 16 live
objects system-wide. No demand paging, swap, DMA or capacity guarantee
under fragmentation. Allocation and revocation are control-plane calls,
not bounded hard-RT operations. Allocate and map before the RT loop.

## Native SDK

Owner, with an existing IPC peer:
```rust
use tempori::{dynamic, shm::{self,Access}};
let region = shm::create(2)?;
let ptr = region.map(Access::ReadWrite)?;
let reader = region.grant(peer, Access::Read)?;
dynamic::send(peer, reader.token())?;
```
Recipient:
```rust
let region = shm::Handle::from_token(dynamic::recv(owner, deadline)?)?;
let ptr = region.map(Access::Read)?;
```
The snippets omit application synchronization and error cleanup. Grants
take effect at grant time, not send time. Revoke if delivery fails. The
token is an index plus non-wrapping generation checked against the exact
destination PID. Knowing a number does not grant access. One grant per
process per object. Only the owner may grant or revoke, and only along an
authorized dynamic IPC channel. No forwarding, no implicit inheritance.
SHM uses its own kernel capability table, not static capd handles.

Map returns a raw address, **not** a Rust slice. Coordinate lifetime,
bounds, layout and synchronization across processes. Prefer offsets and
aligned atomics with release/acquire for control words on RW pages. Do
not write through RO or assume a virtual address is an identity. All
threads see the process mapping, only the leader issues management calls.
Existing futex keys remain process-local. No automatic interprocess wake.
Use IPC for control or poll shared words directly. SHM is not a general
syscall copy buffer. Handle drop has no effect; release explicitly.

## SVC 26 (x0 result / x1 error)
* 83 create(pages) -> owner handle. 84 grant(owner,pid,access) -> peer token.
* 85 map(handle,access) -> base. 0 read-only, 1 read/write. NX always.
  Maximum one mapping per process per object. 86 unmap retains rights.
* 87 revoke(owner,pid) removes the grant and any active mapping.
* 88 close(handle) drops the recipient grant, or destroys the whole object
  for the owner. 89 pages(handle) validates the token and returns length.
* Errors: 2 busy/capacity, 3 invalid arguments or target, 8 denied or
  stale capability, 12 physical memory unavailable.

Each object has a dedicated L2 slot 32–47 above 4 GiB; each mapping
allocates a separate L3 pointing to the same data frames. Destruction
clears all relevant descriptors and completes inner-shareable ASID TLB
invalidation before returning tables and data. A later mapping can reuse
the same virtual address. Owner exit, kill or fault destroys the object;
recipient exit removes only its grant. Cleanup follows worker drain and
precedes AS teardown, including a separate path for failed ELF load.

Run **just test-dynamic**. EL0 peers exchange 1024 sequence/reply pairs
at the first and last words of two shared pages, with no payload syscall.
The diagnostic UART test checks fault classes and addresses for RO write,
remote revoke, local unmap, and NX execution. Also tests stale tokens,
remap, owner kill, zeroing, 2 MiB limit, object exhaustion and final
physical page balance.
