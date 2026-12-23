//! Source-profile recovery for localized regions in Medium.
use super::{Budgets, Candidate, FAST_PATH_BUDGETS};
use crate::multiformat::fast_profile::Sampler;
use crate::scanner::{
    Error, Image,
    read::{Read, Region},
};

/// Read the symbols of `mask` in boxes with a quarter of the sample budgets of Low's fast path,
/// and return the boxes that read nothing.
pub(crate) fn recover_proposals(
    image: Image<'_>,
    proposals: &[crate::scanner::Proposal],
    mask: u64,
    sampler: &mut Sampler,
) -> Result<(Vec<Read>, Vec<Region>), Error> {
    recover_within(
        image,
        proposals,
        mask,
        sampler,
        FAST_PATH_BUDGETS.share(1, 4),
    )
}

/// [`recover_proposals`] for the boxes of a sheet of symbols, with the sample budgets of
/// Low's fast path for every 24 boxes: the sheet's symbols share them.
pub(crate) fn recover_sheet(
    image: Image<'_>,
    proposals: &[crate::scanner::Proposal],
    mask: u64,
    sampler: &mut Sampler,
) -> Result<(Vec<Read>, Vec<Region>), Error> {
    let budgets = FAST_PATH_BUDGETS.share(proposals.len().max(24), 24);
    recover_within(image, proposals, mask, sampler, budgets)
}

fn recover_within(
    image: Image<'_>,
    proposals: &[crate::scanner::Proposal],
    mask: u64,
    sampler: &mut Sampler,
    mut budgets: Budgets,
) -> Result<(Vec<Read>, Vec<Region>), Error> {
    let im = image.view()?;
    let mut reads = Vec::new();
    let mut refined = Vec::new();
    let mut unread = Vec::new();
    for proposal in proposals {
        let before = reads.len() + refined.len();
        let candidate = Candidate::new(image, im, proposal.polygon, mask);
        candidate.scan(sampler, &mut budgets, &mut reads, &mut refined);
        if reads.len() + refined.len() == before {
            unread.push(Region::unknown(proposal.polygon));
        }
    }
    reads.extend(refined);
    Ok((reads, unread))
}
