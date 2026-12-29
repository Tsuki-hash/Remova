//! Read-only registration snapshot. No grant or parsed command survives
//! the batch. Registry edits and launches still verify fresh registrations.
use super::InstalledApp;
use crate::scan_task::cancelled;
use std::{cell::OnceCell, collections::HashMap};

#[derive(Default)]
struct Index {
    keys: HashMap<String, Vec<usize>>,
    products: HashMap<String, Vec<usize>>,
}

pub(crate) struct Snapshot<'a> {
    pub(crate) rows: &'a [InstalledApp],
    index: OnceCell<Option<Index>>,
}

impl<'a> Snapshot<'a> {
    pub(crate) fn new(rows: &'a [InstalledApp]) -> Self {
        Self {
            rows,
            index: OnceCell::new(),
        }
    }

    // No parsing for healthy batches. Include hidden rows, invalid commands
    // and both views because any of them can veto an otherwise eligible row.
    fn index(&self) -> Option<&Index> {
        self.index
            .get_or_init(|| {
                let mut index = Index::default();
                for (i, row) in self.rows.iter().enumerate() {
                    if cancelled() {
                        return None;
                    }
                    index
                        .keys
                        .entry(row.registry_key.to_ascii_lowercase())
                        .or_default()
                        .push(i);
                    for code in super::product_claims(row) {
                        let owners = index.products.entry(code.to_ascii_lowercase()).or_default();
                        if owners.last() != Some(&i) {
                            owners.push(i);
                        }
                    }
                }
                (!cancelled()).then_some(index)
            })
            .as_ref()
    }

    fn permits(&self, app: &InstalledApp, code: &str, remove: bool) -> bool {
        if cancelled() {
            return false;
        }
        let Some(index) = self.index() else {
            return false;
        };
        let Some(keys) = index.keys.get(&app.registry_key.to_ascii_lowercase()) else {
            return false;
        };
        // Registry cleanup requires one original key. The launch path can
        // accept equivalent 32/64-bit views under its existing rule.
        if (remove && keys.len() != 1)
            || !keys
                .iter()
                .any(|&i| !cancelled() && crate::protection::same_registration(app, &self.rows[i]))
        {
            return false;
        }
        let owners = index
            .products
            .get(&code.to_ascii_lowercase())
            .into_iter()
            .flatten();
        for &i in owners {
            if cancelled() {
                return false;
            }
            let row = &self.rows[i];
            if !crate::protection::same_registration(app, row)
                && (remove || !crate::inventory::duplicate_views(app, row))
            {
                return false;
            }
        }
        !cancelled()
    }

    pub(crate) fn permits_removal(&self, app: &InstalledApp, code: &str) -> bool {
        self.permits(app, code, true)
    }

    pub(crate) fn permits_retry(&self, app: &InstalledApp) -> bool {
        if cancelled() {
            return false;
        }
        match super::registered(app) {
            Ok(Some(id)) => {
                self.permits(app, &id, false) && !cancelled() && super::unique_context(&id, app)
            }
            _ => super::verify(app, Some(self.rows)).is_ok(),
        }
    }
}
