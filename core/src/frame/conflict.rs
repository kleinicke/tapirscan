//! Source-pixel identity proofs and competing-payload conflict resolution.
use super::{AssociationBudget, ImageView, ReconciliationWork, Work};

/// Whether the source pixels connect the two bands of equal text.
pub(super) fn same_text_identity(
    im: ImageView<'_>,
    a: [[f64; 2]; 2],
    b: [[f64; 2]; 2],
    budget: &mut AssociationBudget,
    counter: &mut Work,
    work: &mut ReconciliationWork,
) -> bool {
    let mut local = Work::default();
    let connected = crate::identity::connected(im, a, b, budget, &mut local);
    settle_identity(&local, connected, counter, work)
}

/// Charge one identity check's work to `counter`; a truncated check is
/// deferred and proves nothing.
fn settle_identity(
    local: &Work,
    connected: bool,
    counter: &mut Work,
    work: &mut ReconciliationWork,
) -> bool {
    counter.continuity_samples += local.continuity_samples;
    counter.continuity_capped_links += local.continuity_capped_links;
    counter.continuity_rejects += local.continuity_rejects;
    // This helper spends pixels only. Preserve outer mandatory failures and
    // conservatively propagate any future check-budget work added to identity.
    counter.association_checks += local.association_checks;
    if local.association_checks > 0 {
        counter.association_truncated |= local.association_truncated;
    }
    if local.association_truncated > 0 {
        work.optional_identity_deferred += 1;
        return false;
    }
    connected
}
