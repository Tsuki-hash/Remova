use super::*;
use crate::test_support::TempDir;
use std::cell::Cell;
use std::fs;

// Both the process-wide backup root and pending scan paths participate
// in each preflight. Keep them stable through the last ACL verification.
struct Fixture {
    _vault: crate::test_support::EnvVar,
    root: TempDir,
    _scans: crate::scan_allow::TestSession,
    _env: crate::test_support::EnvLock,
}

impl std::ops::Deref for Fixture {
    type Target = TempDir;
    fn deref(&self) -> &TempDir {
        &self.root
    }
}

fn setup() -> (Fixture, Destination, Source) {
    let env = crate::backup::lock_backup_env();
    let scans = crate::scan_allow::test_lock();
    let root = TempDir::new("save");
    crate::backup::apply_private_acl(&root).unwrap();
    let path = root.subdir("Code/User").join("keybindings.json");
    fs::write(&path, b"private keys fixture").unwrap();
    let copy = Source::inspect(path, "keybindings.json".into(), None).unwrap();
    let folder = Destination::capture(root.subdir("Documents/empty"), account().unwrap()).unwrap();
    let vault = crate::test_support::EnvVar::set("REMOVA_BACKUP_DIR", root.subdir("vault"));
    (
        Fixture {
            root,
            _vault: vault,
            _env: env,
            _scans: scans,
        },
        folder,
        copy,
    )
}

#[test]
fn a_changed_source_replaced_destination_or_late_conflict_never_overwrites() {
    for race in [
        "source", "folder", "foreign", "cancel", "approval", "normal",
    ] {
        let (root, dest, source) = setup();
        let original = source.path.clone();
        let out = dest.path.join(&source.name);
        if race == "source" {
            fs::write(&original, b"updated").unwrap();
        }
        if race == "folder" {
            fs::rename(&dest.path, root.join("previous")).unwrap();
            fs::create_dir(&dest.path).unwrap();
        }
        let calls = Cell::new(0);
        let check = || {
            calls.set(calls.get() + 1);
            if race == "foreign" && calls.get() == 2 {
                fs::write(&out, b"other").unwrap();
            }
            if race == "approval" && calls.get() == 2 {
                return Err("copy:stale".into());
            }
            Ok(())
        };
        probe::reset();
        let report = save(&dest, &[source], &[], check, || race == "cancel");
        if matches!(race, "folder" | "cancel") {
            assert_eq!(probe::counts(), [0; 4]);
            println!("denied {race} events={:?}", probe::counts());
        }
        let saved = report.items[0].state == State::Saved;
        assert_eq!(saved, race == "normal", "{race}: {report:?}");
        assert_eq!(
            fs::read_dir(&dest.path).unwrap().count(),
            usize::from(saved || race == "foreign")
        );
        if race == "foreign" {
            assert_eq!(fs::read(out).unwrap(), b"other");
        } else if saved {
            assert_eq!(fs::read(out).unwrap(), fs::read(&original).unwrap());
        }
        assert!(original.exists());
    }
}

#[test]
fn preflight_rejects_protected_locations_original_mappings_and_ambiguous_names() {
    let (_root, dest, src) = setup();
    for raw in [
        r"C:\Windows\Temp",
        r"C:\Users\test\Start Menu\Programs\Startup",
        r"\\server\share\empty",
        r"C:\safe\..\escape",
    ] {
        assert!(Destination::capture(PathBuf::from(raw), dest.sid.clone()).is_err());
    }
    for name in [
        "",
        ".",
        "..",
        "con",
        "COM1.log",
        "aux.txt",
        "PRN .dat",
        "NUL.",
        "Lpt².txt",
        "a:b",
        "a/b",
        "x\\y",
        "name ",
        "nul\0",
    ] {
        assert!(!valid_name(name), "{name}");
    }
    let calls = Cell::new(0);
    let guard = || {
        calls.set(calls.get() + 1);
        Ok(())
    };
    probe::reset();
    for blocked in [
        dest.path.clone(),
        dest.path.join("keybindings.json"),
        dest.path.parent().unwrap().to_owned(),
    ] {
        let report = save(&dest, std::slice::from_ref(&src), &[blocked], guard, || {
            false
        });
        assert_eq!(report.items[0].state, State::Failed);
    }
    let mut duplicate = src.clone();
    duplicate.name.make_ascii_uppercase();
    let result = save(&dest, &[src, duplicate], &[], guard, || false);
    assert!(result.items.iter().all(|i| i.state != State::Saved));
    assert_eq!(calls.get(), 0);
    assert_eq!(probe::counts(), [0; 4]);
    println!("scope denials events={:?}", probe::counts());
    assert_eq!(fs::read_dir(&dest.path).unwrap().count(), 0);
}

#[test]
fn cancelled_stream_wrong_digest_and_missing_publication_support_leave_no_file() {
    for fault in ["cancel", "digest", "volume", "windows"] {
        let (_root, dest, mut source) = setup();
        fs::write(&source.path, vec![77; 1024 * 1024]).unwrap();
        source = Source::inspect(source.path, source.name, None).unwrap();
        if fault == "digest" {
            source.digest = "not-the-recorded-digest".to_owned();
        }
        let polls = Cell::new(0);
        let run = || {
            save(
                &dest,
                std::slice::from_ref(&source),
                &[],
                || Ok(()),
                || {
                    polls.set(polls.get() + 1);
                    fault == "cancel" && polls.get() > 5
                },
            )
        };
        use publish::FileSupportFailure::*;
        let report = match fault {
            "volume" => publish::with_file_support_failure(DispositionUnsupported, run),
            "windows" => publish::with_file_support_failure(LegacyWindows, run),
            _ => run(),
        };
        assert_ne!(report.items[0].state, State::Saved, "{fault}");
        assert_eq!(fs::read_dir(&dest.path).unwrap().count(), 0);
        assert_eq!(fs::metadata(source.path).unwrap().len(), 1024 * 1024);
    }
}

#[test]
fn each_retained_file_is_verified_before_the_next_copy() {
    for add_other in [true, false] {
        let (root, dest, first) = setup();
        let second = root.join("another.txt");
        fs::write(&second, b"second").unwrap();
        let other = Source::inspect(second, "another.txt".into(), None).unwrap();
        probe::reset();
        let report = save(
            &dest,
            &[first, other.clone()],
            &[],
            || {
                // A rename can still be rolled back. Introduce the foreign
                // entry between files, after the first retention has committed.
                if add_other
                    && probe::counts()[probe::KEPT] == 1
                    && dest.path.join("keybindings.json").exists()
                    && !dest.path.join("foreign").exists()
                {
                    fs::write(dest.path.join("foreign"), b"other").unwrap();
                }
                Ok(())
            },
            || false,
        );
        assert_eq!(report.items[0].state, State::Saved, "{report:?}");
        assert_eq!(
            report.items[1].state == State::Saved,
            !add_other,
            "{report:?}"
        );
        assert_eq!(fs::read_dir(&dest.path).unwrap().count(), 2);
        assert_eq!(
            fs::read(dest.path.join("keybindings.json")).unwrap(),
            b"private keys fixture"
        );
        assert!(Destination::capture(dest.path.clone(), dest.sid.clone()).is_err());
        if add_other {
            assert_eq!(fs::read(dest.path.join("foreign")).unwrap(), b"other");
            assert!(!dest.path.join(&other.name).exists());
            let fresh = Destination::capture(root.subdir("retry"), dest.sid.clone()).unwrap();
            let retry = save(
                &fresh,
                std::slice::from_ref(&other),
                &[],
                || Ok(()),
                || false,
            );
            assert_eq!(retry.items[0].state, State::Saved);
            assert_eq!(fs::read_dir(&fresh.path).unwrap().count(), 1);
            assert_eq!(fs::read(fresh.path.join(&other.name)).unwrap(), b"second");
            assert_eq!(fs::read_dir(&dest.path).unwrap().count(), 2);
            assert_eq!(fs::read(dest.path.join("foreign")).unwrap(), b"other");
        } else {
            assert_eq!(fs::read(dest.path.join(&other.name)).unwrap(), b"second");
        }
    }
}

#[test]
fn a_public_target_cannot_receive_private_bytes() {
    let (root, dest, source) = setup();
    let result = std::process::Command::new(crate::regops::sys_tool("icacls.exe"))
        .arg(&dest.path)
        .args(["/grant", "*S-1-1-0:(OI)(CI)R"])
        .output()
        .unwrap();
    assert!(result.status.success());
    let report = save(&dest, &[source], &[], || Ok(()), || false);
    assert_eq!(report.items[0].state, State::Failed);
    assert_eq!(fs::read_dir(&dest.path).unwrap().count(), 0);
    assert_eq!(
        fs::read(root.join("Code/User/keybindings.json")).unwrap(),
        b"private keys fixture"
    );
}

#[test]
#[ignore = "reads a 1 GiB temporary source and cancels the copy mid-stream"]
fn large_stream_cancel_leaves_no_candidate_or_handle() {
    let (root, dest, source) = setup();
    let file = fs::OpenOptions::new()
        .write(true)
        .open(&source.path)
        .unwrap();
    file.set_len(1 << 30).unwrap();
    drop(file);
    let start = std::time::Instant::now();
    let large = Source::inspect(source.path, source.name, None).unwrap();
    let elapsed = start.elapsed();
    let count = Cell::new(0usize);
    probe::reset();
    let saving = std::time::Instant::now();
    let report = save(
        &dest,
        std::slice::from_ref(&large),
        &[],
        || Ok(()),
        || {
            count.set(count.get() + 1);
            count.get() >= 1025
        },
    );
    assert_eq!(report.items[0].reason.as_deref(), Some(CANCEL));
    assert_eq!(fs::read_dir(&dest.path).unwrap().count(), 0);
    let [created, written, renamed, kept] = probe::counts();
    assert_eq!([created, renamed, kept], [1, 0, 0]);
    assert!((1..1 << 30).contains(&written));
    assert_eq!(fs::metadata(&large.path).unwrap().len(), 1 << 30);
    fs::rename(&large.path, root.join("retained.bin")).unwrap();
    println!(
        "large source bytes={} verification_ms={} copy_until_cancel_ms={} checks={} retained=0",
        large.len,
        elapsed.as_millis(),
        saving.elapsed().as_millis(),
        count.get()
    );
}

#[test]
fn previous_scan_fixtures_cannot_change_copy_failures() {
    use crate::scan_allow::{self, AllowScope};
    use std::os::windows::fs::OpenOptionsExt;

    // A cancelled scan retains the previous scope in its own session.
    let app = "other-analysis";
    {
        let _previous = scan_allow::test_lock();
        let old = scan_allow::test_item("cancelled-scan-previous-path");
        scan_allow::remember_for_test(AllowScope::Installer, std::slice::from_ref(&old));
        scan_allow::remember_uninstall_items(app, &[scan_allow::test_item(r"C:\Example")]);
        assert!(!scan_allow::pending_paths().unwrap().is_empty());
        assert!(scan_allow::app_revision(app).is_some());
    }
    let (_root, dest, source) = setup();
    let original = fs::read(&source.path).unwrap();
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&source.path)
        .unwrap();
    let attempt = || {
        probe::reset();
        let report = save(
            &dest,
            std::slice::from_ref(&source),
            &[],
            || Ok(()),
            || false,
        );
        assert_eq!(probe::counts(), [0; 4]);
        assert_eq!(fs::read_dir(&dest.path).unwrap().count(), 0);
        report.items[0].reason.clone()
    };
    assert_eq!(attempt().as_deref(), Some(SOURCE));
    assert!(scan_allow::pending_paths().unwrap().is_empty());
    assert!(scan_allow::app_revision(app).is_none());

    // An active scan must still reject the same operation before opening the source.
    let active = scan_allow::test_item(dest.path.to_str().unwrap());
    scan_allow::remember_for_test(AllowScope::Installer, &[active]);
    assert_eq!(attempt().as_deref(), Some("copy:scope"));
    drop(locked);
    assert_eq!(fs::read(&source.path).unwrap(), original);
}

#[test]
fn unreadable_and_same_length_changes_never_publish_the_selection() {
    use std::os::windows::fs::OpenOptionsExt;
    for race in ["lock", "replace", "scope", "account"] {
        let (root, mut dest, src) = setup();
        let original = fs::read(&src.path).unwrap();
        let mut blocked = vec![];
        let mut holder = None;
        match race {
            "lock" => {
                holder = Some(
                    fs::OpenOptions::new()
                        .read(true)
                        .share_mode(0)
                        .open(&src.path)
                        .unwrap(),
                )
            }
            "replace" => fs::write(&src.path, vec![0u8; original.len()]).unwrap(),
            "scope" => blocked.push(root.join("Documents")),
            "account" => dest.sid.push('2'),
            _ => unreachable!(),
        }
        probe::reset();
        let checks = Cell::new(0);
        let result = save(
            &dest,
            std::slice::from_ref(&src),
            &blocked,
            || {
                checks.set(checks.get() + 1);
                Ok(())
            },
            || false,
        );
        drop(holder);
        let expected = match race {
            "lock" => SOURCE,
            "replace" => CHANGED,
            "scope" => "copy:scope",
            _ => ACCOUNT,
        };
        assert_eq!(result.items[0].state, State::Failed, "{race}");
        assert_eq!(result.items[0].reason.as_deref(), Some(expected), "{race}");
        assert_eq!(fs::read_dir(&dest.path).unwrap().count(), 0);
        assert_eq!(
            fs::read(&src.path).unwrap(),
            if race == "replace" {
                vec![0; original.len()]
            } else {
                original.clone()
            }
        );
        let events = probe::counts();
        if race == "replace" {
            assert_eq!(events, [1, original.len(), 0, 0]);
        } else {
            assert_eq!(events, [0; 4]);
        }
        println!(
            "source {race} reason={expected} checks={} final=0 events={events:?}",
            checks.get()
        );
    }
}

#[test]
fn readback_cancellation_is_not_a_changed_source() {
    let (_root, dest, src) = setup();
    let count = Cell::new(0);
    let report = save(
        &dest,
        std::slice::from_ref(&src),
        &[],
        || Ok(()),
        || {
            count.set(count.get() + 1);
            count.get() >= 4
        },
    );
    assert_eq!(report.items[0].reason.as_deref(), Some(CANCEL));
    assert_eq!(report.items[0].state, State::Skipped);
    assert_eq!(fs::read_dir(&dest.path).unwrap().count(), 0);
    assert_eq!(fs::read(src.path).unwrap(), b"private keys fixture");
}

#[test]
fn a_read_handle_does_not_prove_a_grant_to_another_user() {
    let (_root, dest, src) = setup();
    let source = src.open().unwrap();
    let absent = "S-1-5-21-111111111-222222222-333333333-1444";
    let readers = access::readers(&source, absent, false).unwrap();
    assert!(readers.contains(&dest.sid));
    assert!(!readers.contains(absent));
}

#[test]
fn a_source_grant_removed_during_copy_is_never_reported_as_verified() {
    for phase in [
        probe::CREATED,
        probe::BYTES,
        probe::RENAMED,
        probe::KEPT,
        99,
    ] {
        let (_root, dest, src) = setup();
        let path = src.path.clone();
        let before = access::readers(&src.open().unwrap(), &dest.sid, false).unwrap();
        assert!(before.contains("S-1-5-32-544"));
        probe::reset();
        let mut changed = false;
        probe::ACTION.set(Some(Box::new(move |point| {
            if phase == point && !changed {
                changed = true;
                for args in [&["/inheritance:d"][..], &["/remove:g", "*S-1-5-32-544"][..]] {
                    let result = std::process::Command::new(crate::regops::sys_tool("icacls.exe"))
                        .arg(&path)
                        .args(args)
                        .output()
                        .unwrap();
                    assert!(result.status.success());
                }
            }
        })));
        let report = save(&dest, std::slice::from_ref(&src), &[], || Ok(()), || false);
        probe::ACTION.set(None);
        let after = access::readers(&src.open().unwrap(), &dest.sid, false).unwrap();
        assert_eq!(after.contains("S-1-5-32-544"), phase == 99);
        let result = &report.items[0];
        let totals = probe::counts();
        println!(
            "ACL phase={phase} counts={totals:?} state={:?}",
            result.state
        );
        assert_eq!(
            result.state,
            match phase {
                99 => State::Saved,
                probe::KEPT => State::Unverified,
                _ => State::Failed,
            }
        );
        let retained = usize::from(phase >= probe::KEPT);
        assert_eq!(
            totals,
            [
                1,
                if phase == probe::CREATED {
                    0
                } else {
                    src.len as usize
                },
                usize::from(phase >= probe::RENAMED),
                retained
            ]
        );
        assert_eq!(fs::read_dir(&dest.path).unwrap().count(), retained);
        assert_eq!(fs::read(&src.path).unwrap(), b"private keys fixture");
        if retained == 1 {
            assert_eq!(
                fs::read(dest.path.join(src.name)).unwrap(),
                fs::read(src.path).unwrap()
            );
        }
    }
}

#[test]
fn withdrawing_the_grant_after_rename_prevents_retention() {
    for late in [false, true] {
        let (_root, dest, src) = setup();
        let active = std::rc::Rc::new(Cell::new(true));
        let during = active.clone();
        probe::reset();
        probe::ACTION.set(Some(Box::new(move |event| {
            if event == if late { probe::KEPT } else { probe::RENAMED } {
                during.set(false);
            }
        })));
        let report = save(
            &dest,
            std::slice::from_ref(&src),
            &[],
            || {
                if active.get() {
                    Ok(())
                } else {
                    Err("config:stale".into())
                }
            },
            || false,
        );
        probe::ACTION.set(None);
        assert!(!active.get());
        assert_eq!(probe::counts(), [1, src.len as usize, 1, usize::from(late)]);
        assert_eq!(fs::read_dir(&dest.path).unwrap().count(), usize::from(late));
        assert_eq!(
            report.items[0].state,
            if late { State::Saved } else { State::Failed }
        );
        assert_eq!(fs::read(src.path).unwrap(), b"private keys fixture");
    }
}

#[test]
fn final_authorization_cannot_hide_a_reader_or_destination_change() {
    for phase in [probe::BYTES, probe::RENAMED] {
        for change in ["source", "folder", "foreign", "unchanged"] {
            let (_root, dest, source) = setup();
            let extra = dest.path.join("unrelated.txt");
            let touched = Cell::new(false);
            probe::reset();
            let report = save(
                &dest,
                std::slice::from_ref(&source),
                &[],
                || {
                    if probe::counts()[phase] != 0 && !touched.replace(true) {
                        let adjust = |path: &Path, args: &[&str]| {
                            let output =
                                std::process::Command::new(crate::regops::sys_tool("icacls.exe"))
                                    .arg(path)
                                    .args(args)
                                    .output()
                                    .unwrap();
                            assert!(output.status.success());
                        };
                        match change {
                            "source" => {
                                adjust(&source.path, &["/inheritance:d"]);
                                adjust(&source.path, &["/remove:g", "*S-1-5-32-544"]);
                                let grants =
                                    access::readers(&source.open().unwrap(), &dest.sid, false)
                                        .unwrap();
                                assert!(!grants.contains("S-1-5-32-544"));
                            }
                            "folder" => adjust(&dest.path, &["/grant", "*S-1-5-32-545:(RX)"]),
                            "foreign" => fs::write(&extra, b"unrelated").unwrap(),
                            _ => {}
                        }
                    }
                    Ok(())
                },
                || false,
            );
            let expected = change == "unchanged";
            assert!(
                touched.get(),
                "phase={phase} change={change} events={:?} result={report:?}",
                probe::counts()
            );
            assert_eq!(
                probe::counts(),
                [
                    1,
                    source.len as usize,
                    usize::from(phase == probe::RENAMED || expected),
                    usize::from(expected)
                ],
                "{change} {report:?}"
            );
            assert_eq!(
                report.items[0].state,
                if expected {
                    State::Saved
                } else {
                    State::Failed
                }
            );
            assert_eq!(fs::read(&source.path).unwrap(), b"private keys fixture");
            assert_eq!(dest.path.join(&source.name).exists(), expected);
            if change == "foreign" {
                assert_eq!(fs::read(&extra).unwrap(), b"unrelated");
            }
            assert_eq!(
                fs::read_dir(&dest.path).unwrap().count(),
                usize::from(expected || change == "foreign")
            );
        }
    }
}

#[test]
fn save_fixture_owns_its_protected_paths_for_the_entire_copy() {
    let (root, dest, source) = setup();
    let vault = crate::backup::backup_root();
    assert!(
        vault.starts_with(root.path()),
        "the active backup scope is outside this fixture"
    );
    let protected = Destination::capture(root.subdir("vault/export"), dest.sid.clone()).unwrap();
    probe::reset();
    let report = save(
        &protected,
        std::slice::from_ref(&source),
        &[],
        || Ok(()),
        || false,
    );
    assert_eq!(report.items[0].reason.as_deref(), Some("copy:scope"));
    assert_eq!(probe::counts(), [0; 4]);
    assert!(fs::read_dir(protected.path).unwrap().next().is_none());
    let report = save(
        &dest,
        std::slice::from_ref(&source),
        &[],
        || Ok(()),
        || false,
    );
    assert_eq!(report.items[0].state, State::Saved);
    assert_eq!(probe::counts(), [1, source.len as usize, 1, 1]);
    assert_eq!(
        fs::read(dest.path.join(source.name)).unwrap(),
        b"private keys fixture"
    );
}

#[test]
fn late_stop_does_not_relabel_copy_io_failures_as_cancellation() {
    for kind in ["config", "member"] {
        for late in [false, true] {
            let (_root, dest, src) = setup();
            let id = "copy-independent-error";
            let operation = Operation::begin(kind, id).unwrap();
            probe::reset();
            probe::FAIL_WRITE.set(Some(Box::new(move || {
                if late {
                    assert!(cancel_copy(kind.into(), id.into()));
                }
            })));
            let result = save(
                &dest,
                std::slice::from_ref(&src),
                &[],
                || Ok(()),
                || operation.stopped(),
            );
            assert_eq!(operation.stopped(), late);
            assert_eq!(probe::counts(), [1, 0, 0, 0]);
            assert_eq!(fs::read_dir(&dest.path).unwrap().count(), 0);
            assert_eq!(fs::read(src.path).unwrap(), b"private keys fixture");
            assert_eq!(
                result.items[0].reason.as_deref(),
                Some("copy:write"),
                "{kind} {late}"
            );
            assert_eq!(result.items[0].state, State::Failed);
        }
    }
}

#[test]
fn readback_failure_is_not_replaced_by_a_late_stop() {
    struct FailedRead<'a>(&'a Cell<bool>);
    impl io::Read for FailedRead<'_> {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            self.0.set(true);
            Err(io::Error::other("read failed"))
        }
    }
    let stopped = Cell::new(false);
    assert_eq!(
        copy_digest(FailedRead(&stopped), io::sink(), || stopped.get(), CHANGED).unwrap_err(),
        CHANGED
    );
    assert!(stopped.get());
    assert_eq!(
        copy_digest(io::empty(), io::sink(), || stopped.get(), CHANGED).unwrap_err(),
        CANCEL
    );
    assert!(copy_digest(io::empty(), io::sink(), || false, CHANGED).is_ok());
}

#[test]
fn inspection_preserves_read_failures_even_when_the_owner_stops() {
    for kind in ["config", "member"] {
        for late in [false, true] {
            let (_root, dest, src) = setup();
            let id = "source-read-failure";
            let op = Operation::begin(kind, id).unwrap();
            crate::test_support::io_failure::arm("source", move || {
                if late {
                    assert!(cancel_copy(kind.into(), id.into()));
                }
            });
            probe::reset();
            let result = op
                .locked(|| Source::inspect(src.path.clone(), src.name.clone(), Some(&src.digest)));
            assert_eq!(op.stopped(), late);
            assert_eq!(probe::counts(), [0; 4]);
            assert_eq!(fs::read_dir(dest.path).unwrap().count(), 0);
            assert_eq!(fs::read(&src.path).unwrap(), b"private keys fixture");
            assert_eq!(result.err().as_deref(), Some(SOURCE), "{kind} {late}");
        }
    }
}

#[test]
fn stop_during_first_copy_check() {
    let mut extra = Vec::new();
    for kind in ["config", "member"] {
        for when in [
            "entry",
            "first-check",
            "check-error",
            "before-rename",
            "normal",
        ] {
            let (_root, dest, src) = setup();
            let id = "isolated-stop-check";
            let op = Operation::begin(kind, id).unwrap();
            let checks = Cell::new(0usize);
            let stop = || assert!(cancel_copy(kind.into(), id.into()));
            let verify = || {
                let n = checks.get() + 1;
                checks.set(n);
                if n == 1 && matches!(when, "first-check" | "check-error") {
                    stop();
                    assert_eq!(probe::counts(), [0; 4]);
                    if when == "check-error" {
                        return Err(CHANGED.to_owned());
                    }
                }
                if n == 2 && when == "before-rename" {
                    stop();
                }
                Ok(())
            };
            probe::reset();
            let report = op
                .locked(|| {
                    if when == "entry" {
                        stop();
                    }
                    Ok(save_checked(
                        &dest,
                        std::slice::from_ref(&src),
                        &[],
                        verify,
                        || Ok(()),
                        || op.stopped(),
                    ))
                })
                .unwrap();
            let row = &report.items[0];
            let events = probe::counts();
            let output_count = fs::read_dir(&dest.path).unwrap().count();
            let original = fs::read(&src.path).unwrap();
            assert_eq!(original, b"private keys fixture");
            assert_eq!(op.stopped(), when != "normal");
            assert_eq!(output_count, usize::from(when == "normal"));
            match when {
                "normal" => {
                    assert_eq!(row.state, State::Saved);
                    assert_eq!(events, [1, original.len(), 1, 1]);
                    assert_eq!(fs::read(dest.path.join(&src.name)).unwrap(), original);
                }
                "check-error" => {
                    assert_eq!(row.state, State::Failed);
                    assert_eq!(row.reason.as_deref(), Some(CHANGED));
                    assert_eq!(events, [0; 4]);
                }
                _ => {
                    assert_eq!(row.state, State::Skipped);
                    assert_eq!(row.reason.as_deref(), Some(CANCEL));
                    if when == "before-rename" {
                        assert_eq!(events, [1, original.len(), 0, 0]);
                    } else if events != [0; 4] {
                        extra.push((kind, when, events));
                    }
                }
            }
        }
    }
    // Defer the assertion so that both kinds and their controls are visible.
    assert!(
        extra.is_empty(),
        "temporary files after accepted stop: {extra:?}"
    );
}
