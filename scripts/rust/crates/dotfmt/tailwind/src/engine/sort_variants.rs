
use std::cmp::Ordering;

use smallvec::SmallVec;

use crate::engine::VariantKey;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct VariantWeight(SmallVec<[u64; 1]>);

impl VariantWeight {
    fn set(&mut self, index: usize) {
        let word = index / 64;
        if self.0.len() <= word {
            self.0.resize(word + 1, 0);
        }
        self.0[word] |= 1u64 << (index % 64);
    }
}

impl Ord for VariantWeight {
    fn cmp(&self, other: &Self) -> Ordering {
        let self_len = trimmed_word_len(&self.0);
        let other_len = trimmed_word_len(&other.0);
        match self_len.cmp(&other_len) {
            Ordering::Equal => {}
            ordering => return ordering,
        }
        for index in (0..self_len).rev() {
            match self.0[index].cmp(&other.0[index]) {
                Ordering::Equal => {}
                ordering => return ordering,
            }
        }
        Ordering::Equal
    }
}

impl PartialOrd for VariantWeight {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn trimmed_word_len(words: &[u64]) -> usize {
    words
        .iter()
        .rposition(|word| *word != 0)
        .map_or(0, |index| index + 1)
}

pub(super) struct VariantGroups {
    ranked: Vec<VariantKey>,
}

impl VariantGroups {
    pub(super) fn new<'a>(variants: impl IntoIterator<Item = &'a VariantKey>) -> Self {
        let mut ranked: Vec<VariantKey> = variants.into_iter().cloned().collect();
        ranked.sort();
        ranked.dedup();
        Self { ranked }
    }

    pub(super) fn weight_for(&self, variants: &[VariantKey]) -> Option<VariantWeight> {
        let mut weight = VariantWeight::default();
        for variant in variants {
            weight.set(self.ranked.binary_search(variant).ok()?);
        }
        Some(weight)
    }
}
