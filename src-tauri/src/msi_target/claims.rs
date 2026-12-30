//! Read-only registration snapshot. No grant or parsed command survives
//! the batch. Registry edits and launches still verify fresh registrations.
use super::InstalledApp;
use crate::scan_task::cancelled;
use std::{
    cell::{OnceCell, RefCell},
    collections::HashMap,
};

#[derive(Default)]
struct Index {
    keys: HashMap<String, Vec<usize>>,
    products: HashMap<String, Vec<usize>>,
}

type VendorTargets = HashMap<Vec<String>, Vec<(usize, String)>>;
type ImageId = (u32, u64);

// Different ordinary and silent programs need an argument-independent
// ownership check. An alternate argument list must not hide a shared file.
#[derive(Default)]
struct ImageOwners {
    paths: HashMap<String, Vec<usize>>,
    files: HashMap<ImageId, Vec<usize>>,
}

pub(crate) struct Snapshot<'a> {
    pub(crate) rows: &'a [InstalledApp],
    index: OnceCell<Option<Index>>,
    vendor_targets: OnceCell<Option<VendorTargets>>,
    owners: OnceCell<Option<ImageOwners>>,
    images: RefCell<HashMap<String, Option<ImageId>>>,
}

impl<'a> Snapshot<'a> {
    pub(crate) fn new(rows: &'a [InstalledApp]) -> Self {
        Self {
            rows,
            index: OnceCell::new(),
            vendor_targets: OnceCell::new(),
            owners: OnceCell::new(),
            images: RefCell::default(),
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

    // Keep exact argument order and case. Both command fields, including
    // hidden and otherwise invalid peers, can veto a vendor handoff.
    fn vendor_index(&self) -> Option<&VendorTargets> {
        self.vendor_targets
            .get_or_init(|| {
                let mut index = VendorTargets::new();
                for (row, app) in self.rows.iter().enumerate() {
                    for raw in [&app.uninstall_string, &app.quiet_uninstall_string] {
                        if cancelled() {
                            return None;
                        }
                        if raw.trim().is_empty() {
                            continue;
                        }
                        #[cfg(test)]
                        super::lookup_probe::VENDOR_PARSED
                            .set(super::lookup_probe::VENDOR_PARSED.get() + 1);
                        let Some(argv) = super::split(raw) else {
                            continue;
                        };
                        let Some(exe) = argv.first() else {
                            continue;
                        };
                        let target = super::vendor_target(&argv)
                            .into_iter()
                            .map(str::to_owned)
                            .collect();
                        index.entry(target).or_default().push((row, exe.clone()));
                    }
                }
                Some(index)
            })
            .as_ref()
    }

    fn image_id(&self, image: &str) -> Option<ImageId> {
        *self
            .images
            .borrow_mut()
            .entry(image.to_owned())
            .or_insert_with(|| {
                let path = super::resolve_uninstall_exe(image);
                let file = std::path::Path::new(&path);
                if !file.is_absolute() {
                    return None;
                }
                #[cfg(test)]
                super::lookup_probe::PEER_IDENTITIES
                    .set(super::lookup_probe::PEER_IDENTITIES.get() + 1);
                crate::fsutil::path_id_chain(file).ok()?.last().copied()
            })
    }

    pub(super) fn exclusive_image(&self, app: &InstalledApp, image: &str, file: ImageId) -> bool {
        let Some(owners) = self.owners.get_or_init(|| {
            let mut owners = ImageOwners::default();
            for (row, exe) in self.vendor_index()?.values().flatten() {
                if cancelled() {
                    return None;
                }
                owners
                    .paths
                    .entry(exe.to_ascii_lowercase())
                    .or_default()
                    .push(*row);
                if std::path::Path::new(exe).is_absolute() {
                    if let Some(id) = self.image_id(exe) {
                        owners.files.entry(id).or_default().push(*row);
                    }
                }
            }
            Some(owners)
        }) else {
            return false;
        };
        let mut related = owners
            .paths
            .get(&image.to_ascii_lowercase())
            .into_iter()
            .chain(owners.files.get(&file))
            .flatten();
        !cancelled()
            && related.all(|&i| {
                let peer = &self.rows[i];
                !cancelled()
                    && (crate::protection::same_registration(app, peer)
                        || crate::inventory::duplicate_views(app, peer))
            })
    }

    pub(super) fn permits_vendor(&self, app: &InstalledApp) -> bool {
        let Some(command) = super::vendor_command(app) else {
            return true;
        };
        let Some(argv) = super::split(command) else {
            return false;
        };
        let Some(image) = argv.first() else {
            return false;
        };
        let Some(index) = self.vendor_index() else {
            return false;
        };
        let target: Vec<String> = super::vendor_target(&argv)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let mut selected = None;
        for (i, exe) in index.get(&target).into_iter().flatten() {
            if cancelled() {
                return false;
            }
            let peer = &self.rows[*i];
            if crate::protection::same_registration(app, peer)
                || crate::inventory::duplicate_views(app, peer)
            {
                continue;
            }
            if super::same_image(image, exe)
                || selected
                    .get_or_insert_with(|| self.image_id(image))
                    .is_some_and(|id| self.image_id(exe) == Some(id))
            {
                return false;
            }
        }
        !cancelled()
    }

    pub(crate) fn permits_retry(&self, app: &InstalledApp) -> bool {
        if cancelled() {
            return false;
        }
        match super::registered(app) {
            Ok(Some(id)) => {
                self.permits(app, &id, false) && !cancelled() && super::unique_context(&id, app)
            }
            Ok(None) => self.permits_vendor(app),
            Err(()) => super::companion_in(app, self).is_ok(),
        }
    }
}
