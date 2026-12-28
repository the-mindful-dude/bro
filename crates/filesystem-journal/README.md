# filesystem-journal

Provides an optional durable filesystem implementation of the host-owned `execution::MoveJournalStore` contract.

This crate is an integration adapter, not part of the execution core. The execution crate remains independent of filesystem paths and storage formats. Hosts choose this adapter only when local filesystem persistence is appropriate; database, object-store, encrypted, and remote journal implementations remain possible.

Records are versioned JSON files keyed by a hex-encoded operation ID. Writes use a same-directory temporary file, file synchronization, atomic rename, and directory synchronization. A cross-process exclusive lock serializes store operations. Existing operation IDs are idempotent only when the complete journal matches; conflicting reuse fails. Corrupt records are reported rather than silently discarded.

The store protects journal integrity and crash-safe replacement on filesystems that provide the expected rename and synchronization semantics. It does not provide encryption, replication, backup, multi-host shared-filesystem guarantees, or a distributed transaction with resource providers. Hosts must protect the journal directory and apply their own retention and operational policies.

Verify with `cargo test -p filesystem-journal`.


Journal records include a monotonic revision. The store implements compare-and-swap replacement/removal while holding the same cross-process lock used for reads and writes. Stale revisions are rejected without changing the record; replacements must increment exactly once and preserve immutable move identity. New records are required to start at revision zero. Atomic replacement retains the temporary-file, fsync, rename, and directory-sync publication sequence.
