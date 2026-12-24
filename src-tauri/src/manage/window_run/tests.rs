use super::*;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
struct Fixture {
    rows: RefCell<BTreeMap<String, Read>>,
    approval: RefCell<Read>,
    writes: Cell<u32>,
    fault: Cell<&'static str>,
}
impl Source for Fixture {
    fn names(&self) -> Result<Vec<String>, ()> {
        Ok(self.rows.borrow().keys().cloned().collect())
    }
    fn read(&self, key: &str, name: &str) -> Read {
        if key == RUN {
            return self.rows.borrow().get(name).cloned().unwrap_or(Ok(None));
        }
        if self.writes.get() > 0 && self.fault.get() == "read" {
            return Err("denied");
        }
        self.approval.borrow().clone()
    }
    fn write(&self, _name: &str, enabled: bool) -> Result<(), ()> {
        self.writes.set(self.writes.get() + 1);
        if self.fault.get() == "no-write" {
            return Err(());
        }
        if self.fault.get() == "mismatch" {
            return Ok(());
        }
        let mut bytes = vec![0; 12];
        bytes[0] = if enabled { 2 } else { 3 };
        *self.approval.borrow_mut() = Ok(Some((bytes, 3)));
        if self.fault.get() == "partial" {
            Err(())
        } else {
            Ok(())
        }
    }
}
fn text(s: &str) -> Read {
    Ok(Some((
        s.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect(),
        1,
    )))
}
fn target() -> (crate::test_support::TempDir, String, Identity) {
    let dir = crate::test_support::TempDir::new("direct_run");
    let path = dir.subdir("Program Files").join("Viewer.exe");
    std::fs::write(&path, []).unwrap();
    let pins = fsutil::pin_local_scan_path(&path).unwrap();
    let file = fsutil::object_identity(pins.last().unwrap()).unwrap();
    (dir, path.display().to_string(), file)
}
fn sample(path: &str) -> Fixture {
    let f = Fixture {
        rows: Default::default(),
        approval: RefCell::new(Ok(None)),
        writes: Cell::new(0),
        fault: Cell::new(""),
    };
    f.rows.borrow_mut().insert(
        "One".into(),
        text(&format!("\"{path}\" --flag {}", "s".repeat(200))),
    );
    f
}
#[test]
fn exact_matches_only_never_send_native_arguments() {
    let (_dir, path, file) = target();
    let f = sample(&path);
    let mut rows = f.rows.borrow_mut();
    rows.insert("Two".into(), text(&format!("\"{path}\" --second")));
    rows.insert(
        "Other".into(),
        text(&format!("\"{}\"", path.replace("Viewer", "Other"))),
    );
    rows.insert("Script".into(), text(&format!("wscript.exe \"{path}\"")));
    rows.insert("Invalid".into(), text(&format!("\"{path}\"trailing")));
    rows.insert(
        "Legacy.remova-disabled".into(),
        text(&format!("\"{path}\"")),
    );
    rows.insert("denied".into(), Err("denied"));
    rows.insert("missing".into(), Ok(None));
    drop(rows);
    let (list, permits) = query(&f, &path, file).unwrap();
    assert_eq!(list.entries.len(), 2);
    assert_eq!(permits.len(), 2);
    assert_eq!(
        (list.denied, list.missing, list.invalid, list.legacy),
        (1, 1, 1, 1)
    );
    assert!(!serde_json::to_string(&list).unwrap().contains("--flag"));
    assert_eq!(query(&f, &path, (0, [0; 16])).unwrap().1.len(), 0);
}
#[test]
fn late_argument_and_type_changes_or_bad_flags_never_write() {
    let (_dir, path, file) = target();
    let f = sample(&path);
    let permit = query(&f, &path, file).unwrap().1.remove(0);
    f.rows.borrow_mut().insert(
        "One".into(),
        text(&format!("\"{path}\" --flag {}x", "s".repeat(200))),
    );
    assert_eq!(change(&f, permit, false, || true), Outcome::Changed);
    let permit = query(&f, &path, file).unwrap().1.remove(0);
    f.rows
        .borrow_mut()
        .get_mut("One")
        .unwrap()
        .as_mut()
        .unwrap()
        .as_mut()
        .unwrap()
        .1 = 2;
    assert_eq!(change(&f, permit, false, || true), Outcome::Changed);
    let permit = query(&f, &path, file).unwrap().1.remove(0);
    *f.approval.borrow_mut() = Ok(Some((vec![3], 3)));
    assert_eq!(change(&f, permit, false, || true), Outcome::Invalid);
    assert!(query(&f, &path, file).unwrap().1.is_empty());
    *f.approval.borrow_mut() = Err("denied");
    let list = query(&f, &path, file).unwrap().0;
    assert_eq!(list.entries[0].reason, Some("denied"));
    assert_eq!(f.writes.get(), 0);
}
#[test]
fn verified_disable_and_enable_require_distinct_permits() {
    let (_dir, path, file) = target();
    let f = sample(&path);
    let permit = query(&f, &path, file).unwrap().1.remove(0);
    let id = permit.id.clone();
    assert_eq!(change(&f, permit, false, || true), Outcome::Verified);
    let (list, mut permits) = query(&f, &path, file).unwrap();
    assert_eq!(list.entries[0].enabled, Some(false));
    assert_ne!(permits[0].id, id);
    assert_eq!(
        change(&f, permits.remove(0), true, || true),
        Outcome::Verified
    );
    assert_eq!(f.writes.get(), 2);
}
#[test]
fn missing_denied_unconfirmed_and_no_write_are_distinct() {
    let (_dir, path, file) = target();
    for (fault, verdict) in [
        ("no-write", Outcome::Unchanged),
        ("read", Outcome::Unconfirmed),
        ("partial", Outcome::Unconfirmed),
        ("mismatch", Outcome::Unconfirmed),
    ] {
        let f = sample(&path);
        let p = query(&f, &path, file).unwrap().1.remove(0);
        f.fault.set(fault);
        assert_eq!(change(&f, p, false, || true), verdict);
        let _ = query(&f, &path, file);
        assert_eq!(f.writes.get(), 1);
    }
    for (raw, verdict) in [
        (Err("denied"), Outcome::Denied),
        (Ok(None), Outcome::Missing),
    ] {
        let f = sample(&path);
        let p = query(&f, &path, file).unwrap().1.remove(0);
        f.rows.borrow_mut().insert("One".into(), raw);
        assert_eq!(change(&f, p, false, || true), verdict);
        assert_eq!(f.writes.get(), 0);
    }
}

#[test]
fn restart_during_final_validation_cannot_write_to_startup() {
    use crate::executor::reboot;
    let (_dir, path, file) = target();
    let f = sample(&path);
    let permit = query(&f, &path, file).unwrap().1.remove(0);
    assert_eq!(
        change(&f, permit, false, || reboot::mark_pending("sample")),
        Outcome::Changed
    );
    assert_eq!(f.writes.get(), 0);
    assert_eq!(
        crate::manage::set_startup_enabled("invalid", true),
        Err(reboot::PENDING_MESSAGE.into())
    );
    let permit = query(&f, &path, file).unwrap().1.remove(0);
    assert_eq!(change(&f, permit, false, || true), Outcome::Changed);
    assert_eq!(f.writes.get(), 0);
    reboot::reset_for_test();
    let permit = query(&f, &path, file).unwrap().1.remove(0);
    assert_eq!(change(&f, permit, false, || true), Outcome::Verified);
    assert_eq!(f.writes.get(), 1);
}
