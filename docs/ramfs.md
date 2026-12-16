# Read-only boot RAMFS

RamFs::mount borrows an immutable, uncompressed ustar image. Keep the image
mapped and reserved for as long as its files are in use. The current boot
probe mounts it locally and drops the index after checking the init ELF.
No persistent mount service, EL0 file calls, or shell yet.

The fixed index holds 64 nodes including root and inferred directories.
Only regular files and directories are supported. Duplicate directories merge;
file collisions, parent traversal, links, extensions and over-capacity images
fail the mount. Absolute byte paths are used for read and read_dir. Directory
order is first appearance in the archive. File reads borrow the original bytes.

The QEMU regular smoke fixture contains empty bin/ and dev/, etc/hostname,
and sbin/init (a synthetic ELF header for validation, not executable code).
