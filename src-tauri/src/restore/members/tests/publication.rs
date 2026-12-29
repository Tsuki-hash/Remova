//! Terminate only a child test process. Its parent owns the private directory
//! and reopens the retained object and the independent sealed session.
use super::*;
use crate::restore::{
    self,
    publish::{with_file_support_failure, FileSupportFailure},
};
use std::process::Command;

const CHILD: &str = "REMOVA_TEST_MEMBER_PUBLICATION";
const TEXT: &[u8] = br#"[{"key":"ctrl+1","command":"example"}]"#;

fn child(root: &Path) {
    assert_eq!(root.parent(), Some(std::env::temp_dir().as_path()));
    assert!(root
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("remova_vault-member_"));
    let store = root.join("vault");
    assert_eq!(crate::backup::backup_root(), store);
    let _seals = path_seal::TestStore::new(root.join("seals"));
    let folder = Destination::capture(root.join("output"), safe_copy::account().unwrap()).unwrap();
    let kind = std::env::var("REMOVA_TEST_SAVE_KIND").unwrap();
    let point = std::env::var("REMOVA_TEST_SAVE_POINT").unwrap();
    let op = Operation::begin(
        if kind == "member" { "member" } else { "config" },
        "fixture",
    )
    .unwrap();
    let save = || {
        if kind == "member" {
            let name = std::env::var("REMOVA_TEST_SESSION").unwrap();
            let session = restore::session_path(&name).unwrap();
            let preview = restore::preview_session(&name, &session).unwrap();
            let list = lookup(&preview.member_version.unwrap()).unwrap();
            let page = list.page(None, None, || false).unwrap();
            retrieve(&list, &page.items[0].id, &folder, &op).unwrap()
        } else {
            assert_eq!(kind, "config");
            let source = root.join("Code/User/keybindings.json");
            let inspect =
                || safe_copy::Source::inspect(source.clone(), "keybindings.json".into(), None);
            op.locked(|| {
                let file = inspect()?;
                Ok(safe_copy::save(
                    &folder,
                    std::slice::from_ref(&file),
                    &[root.join("Code")],
                    || {
                        if inspect()? == file {
                            Ok(())
                        } else {
                            Err(STALE.into())
                        }
                    },
                    || op.stopped(),
                ))
            })
            .unwrap()
        }
    };
    safe_copy::probe::reset();
    let report = match point.as_str() {
        "rename" => with_file_support_failure(FileSupportFailure::ExitBeforeKeep, save),
        "reject" => with_file_support_failure(FileSupportFailure::KeepUnsupported, save),
        "keep" => with_file_support_failure(FileSupportFailure::ExitAfterKeep, save),
        "lost" | "success" => save(),
        "public" => {
            let acl = Command::new(crate::regops::sys_tool("icacls.exe"))
                .arg(root.join("output"))
                .args(["/grant", "*S-1-1-0:(OI)(CI)R"])
                .output()
                .unwrap();
            assert!(acl.status.success());
            save()
        }
        _ => panic!("unknown publication point"),
    };
    assert_eq!(report.items.len(), 1);
    let item = &report.items[0];
    let events = safe_copy::probe::counts();
    println!("child {kind} {point} events={events:?}");
    if point == "public" {
        assert_eq!(events, [0; 4]);
        assert_eq!(item.state, safe_copy::State::Failed);
        assert_eq!(item.reason.as_deref(), Some("copy:private"));
    } else if point == "reject" {
        assert_eq!(item.state, safe_copy::State::Failed);
        assert_eq!(item.reason.as_deref(), Some("copy:unsupported"));
    } else {
        assert!(point == "lost" || point == "success");
        assert_eq!(
            events,
            [1, if kind == "config" { TEXT.len() } else { 6 }, 1, 1]
        );
        assert_eq!(item.state, safe_copy::State::Saved, "{item:?}");
    }
    if point == "lost" {
        std::process::exit(25);
    }
}

#[test]
fn copies_survive_only_after_keep_and_never_consume_the_session() {
    if let Some(root) = std::env::var_os(CHILD) {
        child(&PathBuf::from(root));
        return;
    }
    for kind in ["member", "config"] {
        for (point, code, count) in [
            ("public", 0, 0),
            ("rename", 23, 0),
            ("reject", 0, 0),
            ("keep", 24, 1),
            ("lost", 25, 1),
            ("success", 0, 1),
        ] {
            fixture(false, false, 1, |root, dir, id, name| {
                let list = lookup(id).unwrap();
                let output = root.subdir("output");
                let config = root.subdir("Code/User").join("keybindings.json");
                fs::write(&config, TEXT).unwrap();
                let member = dir.join("files/sample-000000.txt");
                let source = if kind == "member" { &member } else { &config };
                let source_id = fsutil::object_identity(&File::open(source).unwrap()).unwrap();
                let start = path_seal::publication_file_digest(source).unwrap();
                let status=Command::new(std::env::current_exe().unwrap())
                    .args(["--exact","restore::members::tests::publication::copies_survive_only_after_keep_and_never_consume_the_session","--nocapture"])
                    .env(CHILD,root.path())
                    .env("REMOVA_TEST_SESSION",name)
                    .env("REMOVA_TEST_SAVE_KIND",kind)
                    .env("REMOVA_TEST_SAVE_POINT",point)
                    .status().unwrap();
                assert_eq!(status.code(), Some(code), "{kind} {point}");
                assert_eq!(fs::read_dir(&output).unwrap().count(), count);
                if count == 1 {
                    let path = output.join(source.file_name().unwrap());
                    assert_eq!(path_seal::publication_file_digest(&path).unwrap(), start);
                    let saved = File::open(&path).unwrap();
                    assert_ne!(fsutil::object_identity(&saved).unwrap(), source_id);
                    assert_eq!(
                        saved.metadata().unwrap().len(),
                        fs::metadata(source).unwrap().len()
                    );
                }
                assert_eq!(fs::read(&member).unwrap(), b"item-0");
                assert_eq!(fs::read(&config).unwrap(), TEXT);
                assert!(!root.join("vault/original").exists());
                let inputs = restore::validate_session(dir, || false).unwrap();
                assert_eq!(fingerprint(&inputs.seal).unwrap(), list.stamp.seal);
                assert_eq!(
                    fsutil::object_identity(&File::open(source).unwrap()).unwrap(),
                    source_id
                );
                println!("{kind} point={point} child={code} final={count} directory_entries={count} digest={start} source=unchanged seal=unchanged");
            });
        }
    }
}
