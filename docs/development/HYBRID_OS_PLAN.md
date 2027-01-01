# Hybrid OS execution and shared storage plan

## Invariants

A translated block is an alternate implementation of guest CPU execution, not
a host OS process or an alternative guest kernel. Direct DOS/ELF/PE user-mode
personalities remain supported separately. For a booted OS, the original guest
kernel owns process identity, address spaces, page permissions, calling
conventions, scheduling, exceptions, interrupts and filesystem state.

A persistent Dine service (daemon) owns one shared guest machine per instance,
with lifecycle independent of clients. Native blocks execute within that
machine's execution context and may call interpreted code, return or receive
callbacks in either direction. They share guest register state (including MMX
and x87), memory, paging, device state and event deadlines. Validate block
identity and guest permissions at entry, synchronize state at exits, and
invalidate translations for modified code or address mapping changes. Do not
allow guest pointers to become unchecked host pointers. IPC is for launch,
control, display and bounded service requests, not per-instruction execution.

## Storage today

Direct DOS mounts already expose host files through Dine. Booted PC
`--hd-folder` creates a temporary partitioned FAT16 image, copies guest-created
and modified files back at the end of the run and never propagates guest
deletions or renames as destructive host operations. During a run, host
metadata changes can be observed independently, but changes are not injected
into the guest disk. A host/guest conflict keeps both versions (the host file
and the recovery image). See [boot documentation](../BOOT.md).

Never patch a mounted raw guest filesystem behind its kernel: FAT allocation
tables, directory entries, delayed writes and open file caches may disagree.
A paused CPU or a completed ATA write is not evidence that the filesystem is
quiescent. COW sessions retain their documented discard semantics.

## Milestones

1. **Safe observation and recovery.** Keep the existing folder disk semantics.
   Observe additions, deletions, renames and metadata changes on a bounded
   host background worker. Report pending refresh; do not treat a metadata
   scan as a reliable transactional change journal. Retain the guest image
   on copy-back conflicts. Refresh only after orderly shutdown or supported
   guest unmount/flush and explicit remount.
2. **Persistent instance service.** Define authenticated local instance
   creation, attach/detach, shutdown, status and launch interfaces. Use
   existing Session and machine ownership rather than duplicating CPU or OS
   implementations. Keep control and display independent of the execution
   thread. Establish a versioned block registration ABI and validate executable
   provenance and architecture; untrusted host executables must not be loaded
   into a privileged daemon.
3. **Hybrid execution.** Start with a synthetic guest cross-boundary call and
   callback, compare register/stack/memory state and exceptions with the scalar
   reference, then test actual guest OS process loading and scheduling. Include
   interrupts, MMX/x87 state, self-modifying code, page faults and context
   switches. Measure native and interpreted retirements separately.
4. **Guest-coordinated shared storage.** Define a bounded, versioned file-level
   request/reply protocol or use an existing guest network filesystem.
   Start with read-only directory/list/stat/read, then open/write/flush/close.
   Introduce OS adapters (DOS redirector, Windows 95 redirector or network
   share, Linux filesystem/network client, ReactOS adapter). A background
   host worker handles file I/O and watches changes; the guest adapter owns
   cache invalidation and guest-visible change notifications. Never bypass
   the guest filesystem by editing mounted sectors.
5. **Bidirectional coherence.** Define sharing modes, locks, timestamps,
   case/alias mapping and explicit rename/delete policy. Handle concurrent
   modification without silent data loss; retain recoverable conflict copies.
   Bound paths and requests, reject traversal and reserved names, constrain
   symlink/reparse point resolution, and test interrupted transfers, disk-full
   failures, restarts and reconnects. Host edits must become guest-visible
   without shutdown; guest flush/close must publish coherent host changes.
   Keep the private guest boot drive separate from the shared directory.

## Acceptance checks

Use disposable guest media and original fixtures. Compare the same file
contents and visibility in host, interpreted guest and translated guest
applications; include concurrent edits, rename, delete, lock conflicts,
disconnect, power-off and restart. Measure propagation delay and guest
CPU overhead under idle and active workloads. Validate Windows 95,
Linux and ReactOS separately; a successful DOS mount does not establish
live sharing for a booted OS.

## Related plans

- [Dine architecture](DINE_ARCHITECTURE.md)
- [Cross-OS native targets](CROSS_OS_NATIVE_TARGETS_PLAN.md)
- [Block compiler](BLOCK_COMPILER.md)
- [Booted PC validation](PC_VALIDATION.md)
