use std::collections::HashMap;
use std::hash::Hash;

/// Rows the user changed that no refresh has shown yet. A form filled from such
/// a row, or a review of it, would bring back what it was before the change.
#[derive(Debug)]
pub(super) struct RecentWrites<K> {
    /// Whether Kite has answered the change.
    rows: HashMap<K, bool>,
}

impl<K> Default for RecentWrites<K> {
    fn default() -> Self {
        Self {
            rows: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash> RecentWrites<K> {
    pub(super) fn sent(&mut self, row: K) {
        self.rows.insert(row, false);
    }

    /// Also after an error: the change may still have been made.
    pub(super) fn answered(&mut self, row: &K) {
        if let Some(answered) = self.rows.get_mut(row) {
            *answered = true;
        }
    }

    /// For replies that do not name the row. Only one such change is out at once.
    pub(super) fn all_answered(&mut self) {
        self.rows.values_mut().for_each(|answered| *answered = true);
    }

    /// The row on screen already has the change.
    pub(super) fn shown(&mut self, row: &K) {
        self.rows.remove(row);
    }

    /// The book on screen was asked for after every answer so far.
    pub(super) fn refreshed(&mut self) {
        self.rows.retain(|_, answered| !*answered);
    }

    pub(super) fn contains(&self, row: &K) -> bool {
        self.rows.contains_key(row)
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}
