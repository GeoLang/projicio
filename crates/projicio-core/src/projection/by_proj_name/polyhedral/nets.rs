// adapted from PROJ src/projections/polyhedral/nets/ (MIT), see LICENSES/PROJ-MIT.txt

// each entry is the 1-based number of that face's parent in the unfolding tree, 0 for the root face
pub(super) const TSEA_NET_PARENTS: &[usize] = &[2, 3, 0, 3];
pub(super) const TRIANGLE_NET_PARENTS: &[usize] = &[3, 3, 0, 3];

pub(super) const ISEA_NET_PARENTS: &[usize] = &[
    6, 7, 8, 9, 10, 11, 12, 0, 13, 14, 7, 8, 8, 9, 10, 11, 12, 13, 14, 15,
];

pub(super) const DSEA_NET_PARENTS: &[usize] = &[4, 7, 8, 0, 9, 10, 3, 4, 4, 5, 6, 9];
pub(super) const A5_NET_PARENTS: &[usize] = &[4, 6, 8, 9, 6, 0, 2, 12, 10, 5, 7, 11];
pub(super) const CRESCENT_NET_PARENTS: &[usize] = &[4, 3, 4, 0, 4, 5, 8, 9, 4, 9, 10, 9];
pub(super) const FLOWER_NET_PARENTS: &[usize] = &[4, 1, 1, 0, 1, 1, 12, 12, 4, 12, 12, 9];
