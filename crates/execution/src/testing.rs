//! Reusable conformance checks for host-provided execution persistence adapters.

use crate::{MoveJournalStore, ResourceMoveJournal, ResourceMoveState};
use resource::ResourceDescriptor;

/// Results from a successful journal-store contract verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveJournalStoreConformanceReport {
    /// Adapter identity supplied by the test caller.
    pub store_name: String,
    /// Contract behaviors exercised by the harness.
    pub cases: Vec<String>,
}

/// Exercise the public journal-store contract against an injected adapter.
///
/// The namespace must be unique for the target store. The harness refuses to
/// overwrite existing records and removes its fixtures after successful
/// verification. If a check fails, remaining records are intentionally left
/// available for diagnosis.
pub fn run_move_journal_store_conformance(
    store: &dyn MoveJournalStore,
    namespace: &str,
) -> anyhow::Result<MoveJournalStoreConformanceReport> {
    anyhow::ensure!(!namespace.trim().is_empty(), "conformance namespace cannot be empty");
    anyhow::ensure!(namespace.len() <= 96, "conformance namespace exceeds 96 bytes");

    fn make_journal(operation_id: &str) -> anyhow::Result<ResourceMoveJournal> {
        let source_id = format!("{operation_id}:source");
        let destination_id = format!("{operation_id}:destination");
        let source_locator = format!("source://{operation_id}");
        let destination_locator = format!("archive://{operation_id}");
        let source = ResourceDescriptor::new(source_id, "file", Some(source_locator.as_str()))?
            .with_provider("conformance-source");
        let destination = ResourceDescriptor::new(destination_id, "file", Some(destination_locator.as_str()))?
            .with_provider("conformance-destination");
        Ok(ResourceMoveJournal {
            schema_version: 1,
            revision: 0,
            operation_id: operation_id.to_owned(),
            source,
            destination,
            source_provider: "conformance-source".into(),
            destination_provider: "conformance-destination".into(),
            bytes: 17,
            media_type: Some("application/octet-stream".into()),
            content_fingerprint: 0x5eed,
            state: ResourceMoveState::SourceDeletionPending,
        })
    }

    let lifecycle_id = format!("{namespace}:lifecycle");
    let cas_id = format!("{namespace}:cas");
    anyhow::ensure!(store.load_pending(&lifecycle_id)?.is_none(), "lifecycle conformance identity already exists");
    anyhow::ensure!(store.load_pending(&cas_id)?.is_none(), "CAS conformance identity already exists");

    let mut cases = Vec::new();
    let lifecycle = make_journal(&lifecycle_id)?;
    store.save_pending(&lifecycle)?;
    anyhow::ensure!(store.load_pending(&lifecycle_id)? == Some(lifecycle.clone()),
        "saved journal did not round-trip");
    cases.push("save_load_round_trip".into());

    store.save_pending(&lifecycle)?;
    anyhow::ensure!(store.load_pending(&lifecycle_id)? == Some(lifecycle.clone()),
        "identical save was not idempotent");
    cases.push("idempotent_save".into());

    let listed = store.list_pending()?;
    anyhow::ensure!(listed.iter().filter(|item| item.operation_id == lifecycle_id).count() == 1,
        "list_pending must return the saved identity exactly once");
    cases.push("list_visibility".into());

    let mut collision = lifecycle.clone();
    collision.bytes += 1;
    anyhow::ensure!(store.save_pending(&collision).is_err(),
        "store accepted conflicting reuse of an operation id");
    anyhow::ensure!(store.load_pending(&lifecycle_id)? == Some(lifecycle.clone()),
        "conflicting save modified the original journal");
    cases.push("identity_collision_rejection".into());

    let cas = make_journal(&cas_id)?;
    store.save_pending(&cas)?;
    anyhow::ensure!(!store.compare_and_swap_pending(&cas_id, 9, None)?,
        "store accepted a stale revision");
    cases.push("stale_revision_rejection".into());

    let mut next = cas.clone();
    next.revision = 1;
    anyhow::ensure!(store.compare_and_swap_pending(&cas_id, 0, Some(&next))?,
        "store rejected a valid revision transition");
    anyhow::ensure!(store.load_pending(&cas_id)? == Some(next.clone()),
        "replacement journal did not round-trip");
    cases.push("revision_advancement".into());

    anyhow::ensure!(!store.compare_and_swap_pending(&cas_id, 0, None)?,
        "store accepted stale conditional removal");
    cases.push("stale_removal_rejection".into());

    let mut altered = next.clone();
    altered.bytes += 1;
    altered.revision = 2;
    anyhow::ensure!(store.compare_and_swap_pending(&cas_id, 1, Some(&altered)).is_err(),
        "store accepted mutation of immutable journal data");
    anyhow::ensure!(store.load_pending(&cas_id)? == Some(next.clone()),
        "invalid replacement modified the current journal");
    cases.push("immutable_identity_enforcement".into());

    anyhow::ensure!(store.compare_and_swap_pending(&cas_id, 1, None)?,
        "store rejected valid conditional removal");
    anyhow::ensure!(store.load_pending(&cas_id)?.is_none(),
        "conditionally removed journal remains visible");
    cases.push("conditional_removal".into());

    anyhow::ensure!(store.remove_pending(&lifecycle_id)?,
        "store failed to remove lifecycle fixture");
    anyhow::ensure!(!store.remove_pending(&lifecycle_id)?,
        "removing an absent journal must return false");
    anyhow::ensure!(store.load_pending(&lifecycle_id)?.is_none(),
        "removed lifecycle journal remains visible");
    cases.push("idempotent_removal".into());

    Ok(MoveJournalStoreConformanceReport {
        store_name: std::any::type_name_of_val(store).to_owned(),
        cases,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InMemoryMoveJournalStore;

    #[test]
    fn in_memory_store_passes_shared_conformance_suite() {
        let store = InMemoryMoveJournalStore::default();
        let report = run_move_journal_store_conformance(&store, "memory-conformance").unwrap();
        assert_eq!(report.cases.len(), 10);
        assert!(store.list_pending().unwrap().is_empty());
    }
}
