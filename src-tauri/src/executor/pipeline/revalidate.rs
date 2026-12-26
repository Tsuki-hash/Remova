//! Every later pass may shrink the original plan, never extend it.
use super::CleanupPlan;
use crate::{
    apps::InstalledApp,
    policy::CleanupSource,
    protection::{self, tree},
    scanner::{self, CleanupItem, Confidence, RiskLevel},
};
use std::collections::HashSet;

fn fresh_keys(items: &[CleanupItem]) -> HashSet<String> {
    items
        .iter()
        .filter(|it| {
            it.confidence == Confidence::Confirmed
                && it.risk == RiskLevel::Low
                && !it.shared
                && !it.service_bound
                && !it.user_data
                && !it.user_library
        })
        .filter_map(crate::scan_allow::authorized_item_key)
        .collect()
}

fn refreshed(app: &InstalledApp, receipt: Option<u64>) -> HashSet<String> {
    if receipt.is_none() {
        return HashSet::new();
    }
    scanner::fs_scans::clear_scan_caches();
    scanner::refresh_named_roots();
    crate::regscan::invalidate_subkey_cache();
    scanner::reg_scans::invalidate_muicache_cache();
    let current = scanner::analyze_associations(
        &app.name,
        &app.install_location,
        &app.publisher,
        &app.registry_key,
        &app.source,
    );
    if !current.degraded.is_empty() {
        return HashSet::new();
    }
    fresh_keys(&current.items)
}

fn current_policy(
    app: &InstalledApp,
    source: CleanupSource,
    items: &mut [CleanupItem],
) -> Result<crate::ignore::IgnoreList, String> {
    let ignore = crate::ignore::load_checked()?;
    if !source.is_scoped_scan() {
        crate::ignore::require_visible_app(&ignore, app)?;
    }
    if items.iter().any(protection::is_fs) {
        scanner::reg_scans::invalidate_service_snapshot();
        scanner::reg_scans::mark_service_bound(items);
    }
    Ok(ignore)
}

pub(super) fn for_backup(
    app: &InstalledApp,
    source: CleanupSource,
    plan: &CleanupPlan,
) -> Result<(), String> {
    let mut items = plan.allowed.clone();
    let ignore = current_policy(app, source, &mut items)?;
    let mut owners = None;
    let mut orphan = None;
    for item in &items {
        if !crate::policy::gate_cleanup_item(Some(app), item, source, &ignore).is_allow() {
            return Err(tree::CHANGED.into());
        }
        if protection::is_fs(item) {
            plan.trees
                .get(&item.path)
                .ok_or(tree::UNKNOWN)?
                .check_rules(&ignore)?;
            if source == CleanupSource::Orphan {
                orphan
                    .get_or_insert_with(crate::orphans::CleanupOwnership::read)
                    .verify(std::path::Path::new(&item.path))?;
            } else {
                owners
                    .get_or_insert_with(|| {
                        protection::Owners::read((!source.is_scoped_scan()).then_some(app))
                    })
                    .verify(&item.path)?;
            }
        }
    }
    Ok(())
}

pub(super) fn before_delete(
    app: &InstalledApp,
    source: CleanupSource,
    plan: &mut CleanupPlan,
    after_vendor: bool,
    receipt: Option<u64>,
) -> Option<crate::ignore::WriteRules> {
    if plan.allowed.is_empty() {
        return None;
    }
    let policy = current_policy(app, source, &mut plan.allowed);
    let present = after_vendor.then(|| refreshed(app, receipt));
    let mut owners = None;
    let mut dependency_changed = false;
    plan.allowed.retain(|it| {
        let mut refusal = || -> Result<(), &'static str> {
            if receipt.is_some()
                && it.kind == scanner::ItemKind::Registry
                && it.path.eq_ignore_ascii_case(&app.registry_key)
            {
                // The caller verified the uninstall receipt. Recheck the key
                // itself too, since a replacement can appear after that check.
                return Err(match crate::regops::key_present(&it.path) {
                    Some(false) => "registry entry missing",
                    Some(true) => crate::scan_allow::APP_OBJECT_CHANGED,
                    None => "uninstall registration could not be verified",
                });
            }
            let ignore = policy.as_ref().map_err(|_| tree::UNKNOWN)?;
            let gate = crate::policy::gate_cleanup_item(Some(app), it, source, ignore);
            if !gate.is_allow() {
                return Err(gate.message());
            }
            if protection::is_fs(it)
                && crate::fsutil::scan_path_metadata(std::path::Path::new(&it.path))
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                return Err("path missing");
            }
            if let Some(fresh) = &present {
                let key = crate::scan_allow::authorized_item_key(it).ok_or(tree::UNKNOWN)?;
                if !fresh.contains(&key) {
                    return Err(tree::CHANGED);
                }
            }
            if protection::is_fs(it) {
                plan.trees
                    .get(&it.path)
                    .ok_or(tree::UNKNOWN)?
                    .check_rules(ignore)?;
            }
            if protection::is_fs(it) && source != CleanupSource::Orphan {
                owners
                    .get_or_insert_with(|| {
                        protection::Owners::read(
                            (!after_vendor && !source.is_scoped_scan()).then_some(app),
                        )
                    })
                    .verify(&it.path)?;
            }
            Ok(())
        };
        if let Err(message) = refusal() {
            let changed = !matches!(message, "path missing" | "registry entry missing");
            dependency_changed |= changed;
            if protection::is_fs(it) && message != "path missing" {
                plan.protected.push(it.clone());
            }
            plan.refused.push(super::ItemDetail {
                disposition: changed.then_some(crate::executor::Disposition::Unverified),
                scope: crate::scanner::path_scope(it).map(str::to_owned),
                path: it.path.clone(),
                kind: format!("{:?}", it.kind).to_lowercase(),
                status: "skipped".into(),
                message: message.into(),
            });
            return false;
        }
        true
    });
    // Only items that had already passed selection can invalidate this
    // dependency. An independently protected document is never a prerequisite.
    if dependency_changed && !after_vendor && !source.is_scoped_scan() {
        plan.allowed.retain(|item| {
            if item.kind != scanner::ItemKind::Registry
                || !item.path.eq_ignore_ascii_case(&app.registry_key)
            {
                return true;
            }
            plan.refused.push(super::ItemDetail {
                disposition: Some(crate::executor::Disposition::Unverified),
                scope: None,
                path: item.path.clone(),
                kind: "registry".into(),
                status: "skipped".into(),
                message: crate::scan_allow::APP_OBJECT_CHANGED.into(),
            });
            false
        });
    }
    policy.ok().map(crate::ignore::WriteRules::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_same_confirmed_low_risk_objects_can_survive() {
        let mut it = crate::scan_allow::tests::cleanup_item(r"C:\Acme\Scratch");
        it.risk = RiskLevel::Low;
        it.confidence = Confidence::Confirmed;
        let original = crate::scan_allow::authorized_item_key(&it).unwrap();
        assert!(fresh_keys(&[it.clone()]).contains(&original));
        let mut shared = it.clone();
        shared.shared = true;
        let mut extra = it.clone();
        extra.path.push('2');
        let mut changed = it.clone();
        changed.risk = RiskLevel::Medium;
        it.user_library = true;
        let keys = fresh_keys(&[extra, shared, it, changed]);
        assert_eq!(keys.len(), 1);
        assert!(!keys.contains(&original));
    }
}
