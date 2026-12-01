use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct OrderTable {
    orders: HashMap<String, Option<i64>>,
    source: String,
}

impl OrderTable {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn from_pairs(pairs: impl IntoIterator<Item = (String, Option<i64>)>) -> Self {
        Self {
            orders: pairs.into_iter().collect(),
            source: "project".to_owned(),
        }
    }

    pub fn with_source(mut self, source: impl Into<String>) -> Self {
        self.source = source.into();
        self
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn len(&self) -> usize {
        self.orders.len()
    }

    pub fn is_empty(&self) -> bool {
        self.orders.is_empty()
    }

    pub fn order(&self, class: &str) -> Option<Option<i64>> {
        self.orders.get(class).copied()
    }

    pub(crate) fn is_known(&self, class: &str) -> bool {
        self.orders.get(class).is_some_and(Option::is_some)
    }

    pub fn insert(&mut self, class: impl Into<String>, order: Option<i64>) {
        self.orders.insert(class.into(), order);
    }

    pub fn pairs(&self) -> impl Iterator<Item = (&str, Option<i64>)> {
        self.orders
            .iter()
            .map(|(class, order)| (class.as_str(), *order))
    }
}

// The sorter lives with the rest of the sorting facade; keep the historical
// `crate::order::Sorter` path working for callers.
pub use crate::sorter::Sorter;
