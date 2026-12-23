//! Source-profile recovery for localized regions in Medium.
use super::{Candidate, ROWS, sample_line};
use crate::{
    Error, Image, ImageView,
    read::{Read, Region},
};

/// Reuse confirmed oriented source profiles for localized regions.
pub(crate) fn recover_proposals(
    image: Image<'_>,
    proposals: &[crate::Proposal],
    mask: u64,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> Result<(Vec<Read>, Vec<Region>), Error> {
    recover_within(image, proposals, mask, sampler, RECOVERY_BUDGETS)
}

/// [`recover_proposals`] for the boxes of a sheet of symbols, with the sample budgets of
/// Low's fast path for every 24 boxes: the sheet's symbols share them.
#[cfg(not(feature = "low"))]
pub(crate) fn recover_sheet(
    image: Image<'_>,
    proposals: &[crate::Proposal],
    mask: u64,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
) -> Result<(Vec<Read>, Vec<Region>), Error> {
    let share = |budget: usize| budget * proposals.len().max(24) / 24;
    let budgets = super::Budgets {
        continuity: share(super::FAST_PATH_BUDGETS.continuity),
        refinement: share(super::FAST_PATH_BUDGETS.refinement),
        dense: share(super::FAST_PATH_BUDGETS.dense),
    };
    recover_within(image, proposals, mask, sampler, budgets)
}

/// Sample budgets of localized recovery: continuity rows, refinement rows and dense rows.
const RECOVERY_BUDGETS: super::Budgets = super::Budgets {
    continuity: 131_072,
    refinement: 32_768,
    dense: 32_768,
};

/// Recover localized regions from source profiles within `budgets`.
fn recover_within(
    image: Image<'_>,
    proposals: &[crate::Proposal],
    mask: u64,
    sampler: &mut barcode_research_core::fast_profile::Sampler,
    budgets: super::Budgets,
) -> Result<(Vec<Read>, Vec<Region>), Error> {
    let im = ImageView::new(
        image.data,
        image.width,
        image.height,
        image.channels,
        image.stride,
    )?;
    let mut reads = Vec::new();
    let mut refined = Vec::new();
    let mut unread = Vec::new();
    let mut continuity_budget = budgets.continuity;
    let mut refinement_budget = budgets.refinement;
    let mut refinement_lines = 0;
    let mut dense_budget = budgets.dense;
    let mut dense_lines = 0;
    for proposal in proposals.iter().take(32) {
        let mut candidate = Candidate::new(image, im, proposal.polygon, mask, continuity_budget);
        for (row, &v) in ROWS.iter().enumerate() {
            sample_line(&mut candidate, sampler, row, v);
        }
        continuity_budget = candidate.remaining;
        let refined_count = candidate.refine(
            sampler,
            &mut refinement_budget,
            &mut refinement_lines,
            &mut dense_budget,
            &mut dense_lines,
        );
        let before = reads.len() + refined.len();
        candidate.append_confirmed(refined_count > 0, &mut reads, &mut refined);
        if reads.len() + refined.len() == before {
            unread.push(Region::unknown(proposal.polygon));
        }
    }
    reads.extend(refined);
    Ok((reads, unread))
}
