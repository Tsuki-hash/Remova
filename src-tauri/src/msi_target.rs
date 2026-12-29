//! One command grammar, two consumers. Conflicting evidence can veto an
//! inventory match, but can never be promoted to an executable action.
use crate::apps::InstalledApp;
mod claims;
pub(crate) use claims::Snapshot;

pub(crate) struct Product {
    pub(crate) codes: Vec<String>,
    pub(crate) uninstall: bool,
    valid: bool,
}

impl Product {
    pub(crate) fn target(&self) -> Option<String> {
        match self.codes.as_slice() {
            [one] if self.valid => Some(one.clone()),
            _ => None,
        }
    }
}

pub(crate) fn code(s: &str) -> Option<String> {
    if s.len() != 38 || !s.starts_with('{') || !s.ends_with('}') {
        return None;
    }
    crate::msiconsistency::normalize_product_code(s).map(|c| c.to_ascii_lowercase())
}

pub(crate) fn parse(raw: &str) -> Option<Product> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let mut product = Product {
        codes: Vec::new(),
        uninstall: false,
        valid: false,
    };
    let Some(tokens) = split(raw) else {
        return Some(product);
    };
    let (exe, args) = tokens.split_first()?;
    if let Some(id) = code(exe) {
        product.codes.push(id);
        product.valid = args.is_empty();
        return Some(product);
    }
    let leaf = exe.rsplit(['\\', '/']).next()?;
    if !leaf.eq_ignore_ascii_case("msiexec") && !leaf.eq_ignore_ascii_case("msiexec.exe") {
        return None;
    }
    let mut args = args.iter();
    let mut valid = true;
    let mut actions = 0;
    let mut package = false;
    let mut uninstall_operands = Vec::new();
    while let Some(arg) = args.next() {
        let lower = arg.to_ascii_lowercase();
        let Some(body) = lower.strip_prefix(['/', '-']) else {
            // A product code does not describe the extent of the operation.
            // In particular a maintenance action can be scoped to a patch or
            // feature. Never silently drop arbitrary Installer properties.
            // Feature identifiers can differ only by case.
            valid &= arg == "REMOVE=ALL"
                || arg.strip_prefix("REBOOT=").is_some_and(|v| {
                    v.eq_ignore_ascii_case("ReallySuppress") || v.eq_ignore_ascii_case("Suppress")
                });
            continue;
        };
        if body == "log"
            || body
                .strip_prefix('l')
                .is_some_and(|flags| flags.chars().all(|c| "iwearucmopvx+!*".contains(c)))
        {
            valid &= args
                .next()
                .is_some_and(|file| !file.is_empty() && !file.starts_with(['/', '-']));
        } else if body.starts_with('f') && body != "forcerestart" {
            // Repairs supply evidence against an old-location match only.
            valid = false;
            let (flags, attached) =
                body[1..].split_at(body[1..].find('{').unwrap_or(body.len() - 1));
            if flags.chars().all(|c| "poumscaev".contains(c)) {
                if let Some(id) = if attached.is_empty() {
                    args.next().and_then(|v| code(v))
                } else {
                    code(attached)
                } {
                    product.codes.push(id);
                }
            }
        } else if body.starts_with(['x', 'i']) || matches!(body, "uninstall" | "package") {
            package |= body == "package";
            product.uninstall |=
                (body.starts_with('x') || body == "uninstall") && lower.starts_with('/');
            actions += 1;
            let attached = if matches!(body, "uninstall" | "package") {
                ""
            } else {
                &body[1..]
            };
            let id = if attached.is_empty() {
                args.next().and_then(|v| code(v))
            } else {
                code(attached)
            };
            if body == "uninstall" {
                uninstall_operands.extend(id);
            } else if let Some(id) = id {
                product.codes.push(id);
            } else {
                valid = false;
            }
            valid &= lower.starts_with('/') && !package;
        } else if !matches!(
            body,
            "quiet"
                | "passive"
                | "q"
                | "qn"
                | "qn+"
                | "qb"
                | "qb!"
                | "qb+"
                | "qb-"
                | "qb-!"
                | "qb!-"
                | "qb+!"
                | "qb!+"
                | "qr"
                | "qf"
                | "norestart"
                | "promptrestart"
                | "forcerestart"
        ) {
            valid = false;
        }
    }
    // With /package the /uninstall operand is a patch, in either order.
    if !package {
        product.codes.extend(uninstall_operands);
    }
    product.valid = valid && actions == 1 && product.codes.len() == 1;
    Some(product)
}

// The image identifies a launcher, not necessarily the product. Only
// presentation switches can differ. Opaque values retain order and case.
fn vendor_target(argv: &[String]) -> Vec<&str> {
    argv.iter()
        .skip(1)
        .map(String::as_str)
        .filter(|arg| {
            !matches!(
                arg.to_ascii_lowercase().as_str(),
                "/s" | "-s"
                    | "/quiet"
                    | "--quiet"
                    | "/silent"
                    | "--silent"
                    | "-silent"
                    | "/verysilent"
                    | "/suppressmsgboxes"
                    | "/norestart"
                    | "/qn"
            )
        })
        .collect()
}

/// Only absolute images may be launched. A bare `unins000.exe /S` is resolved
/// through the process CWD/PATH and can be hijacked by a local user, so bare
/// names are first pinned to System32. Unknown bare names still become an
/// absolute (usually nonexistent) System32 path instead of a PATH lookup.
pub(crate) fn resolve_uninstall_exe(exe: &str) -> String {
    if uninstall_exe_is_absolute(exe) {
        return exe.to_string();
    }
    // Only a bare file name may be pinned to System32. A relative path with
    // separators or `..` must not be joined into an absolute path that escapes
    // System32; return empty so the caller refuses it.
    let bare =
        std::path::Path::new(exe).components().count() == 1 && !exe.contains(['\\', '/', ':']);
    if bare {
        crate::regops::sys_tool(exe)
    } else {
        String::new()
    }
}

pub(crate) fn uninstall_exe_is_absolute(exe: &str) -> bool {
    let absolute = std::path::Path::new(exe).is_absolute();
    // A UNC/device path can run a remote image and trigger an outbound SMB
    // authentication. Only drive-letter absolute paths are accepted.
    absolute && !exe.starts_with(r"\\") && !exe.starts_with("//")
}

fn same_image(a: &str, b: &str) -> bool {
    let a = resolve_uninstall_exe(a);
    let b = resolve_uninstall_exe(b);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    a.replace('/', "\\")
        .eq_ignore_ascii_case(&b.replace('/', "\\"))
}

pub(crate) fn resolve(normal: &str, quiet: &str) -> Result<Option<String>, ()> {
    let mut target = None;
    let mut image: Option<Vec<String>> = None;
    for raw in [normal, quiet]
        .into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(action) = parse(raw) {
            let id = action.target().ok_or(())?;
            if target.as_ref().is_some_and(|old| old != &id) {
                return Err(());
            }
            target = Some(id);
        } else {
            let argv = split(raw).ok_or(())?;
            let exe = argv.first().filter(|s| !s.is_empty()).ok_or(())?;
            if let Some(prior) = &image {
                if !same_image(&prior[0], exe) || vendor_target(prior) != vendor_target(&argv) {
                    return Err(());
                }
            }
            image = Some(argv);
        }
    }
    if image.is_some() && target.is_some() {
        return Err(());
    }
    Ok(target)
}

pub(crate) fn registered(app: &InstalledApp) -> Result<Option<String>, ()> {
    let target = resolve(&app.uninstall_string, &app.quiet_uninstall_string)?;
    if let (Some(id), Some(key)) = (
        &target,
        code(app.registry_key.rsplit('\\').next().unwrap_or_default()),
    ) {
        if id != &key {
            return Err(());
        }
    }
    Ok(target)
}

type InstallerProperty = Result<Option<String>, ()>;

fn property_text(result: u32, n: u32, buf: &[u16]) -> InstallerProperty {
    if result != 0 || n as usize >= buf.len() {
        return Err(());
    }
    if n == 0 {
        return Ok(None);
    }
    let bytes = &buf[..n as usize];
    if bytes.contains(&0) || buf[n as usize] != 0 {
        return Err(());
    }
    String::from_utf16(bytes).map(Some).map_err(|_| ())
}

fn record_properties(
    app: &InstalledApp,
    guid_key: bool,
    location: InstallerProperty,
    version: InstallerProperty,
) -> bool {
    let (Ok(location), Ok(version)) = (location, version) else {
        return false;
    };
    let expected = crate::regops::expand_env_string(app.install_location.trim().trim_matches('"'));
    location.as_deref().map_or(guid_key, |path| {
        crate::inventory::normalized(path) == crate::inventory::normalized(&expected)
    }) && (app.version.is_empty() || version.as_ref().map_or(guid_key, |v| v == &app.version))
}

/// Broken-registration removal requires an explicit
/// uninstall action, and every other non-empty action must agree with it.
pub(crate) fn removal_product(app: &InstalledApp) -> Result<Option<String>, ()> {
    let explicit = [&app.uninstall_string, &app.quiet_uninstall_string]
        .into_iter()
        .filter_map(|raw| parse(raw))
        .any(|action| action.uninstall);
    if !explicit {
        return Ok(None);
    }
    registered(app)
}

#[cfg(test)]
pub(crate) mod lookup_probe {
    thread_local! {
      pub(crate) static PARSED:std::cell::Cell<usize>=const {std::cell::Cell::new(0)};
      pub(crate) static NEXT:std::cell::Cell<Option<u32>>=const{std::cell::Cell::new(None)};
      pub(crate) static CALLS:std::cell::Cell<Option<usize>>=const{std::cell::Cell::new(None)};
    }
}
fn unique_context(id: &str, app: &InstalledApp) -> bool {
    #[cfg(test)]
    if let Some(n) = lookup_probe::CALLS.get() {
        lookup_probe::CALLS.set(Some(n + 1));
        return true;
    }
    context_matches(id, app, false)
}

/// Orphan registration cleanup must also work when Installer explicitly
/// confirms absence. Failure to enumerate is never evidence of absence.
pub(crate) fn record_context(id: &str, app: &InstalledApp) -> bool {
    context_matches(id, app, true)
}

fn context_matches(id: &str, app: &InstalledApp, record_only: bool) -> bool {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::System::ApplicationInstallationAndServicing::{
        MsiEnumProductsExW, MsiGetProductInfoExW, INSTALLPROPERTY_INSTALLLOCATION,
        INSTALLPROPERTY_VERSIONSTRING, MSIINSTALLCONTEXT, MSIINSTALLCONTEXT_ALL,
        MSIINSTALLCONTEXT_MACHINE, MSIINSTALLCONTEXT_USERMANAGED, MSIINSTALLCONTEXT_USERUNMANAGED,
    };
    let wide = crate::fsutil::to_wide(id);
    let mut scope = MSIINSTALLCONTEXT::default();
    let mut found = [0u16; 39];
    let query = |i, found: &mut [u16; 39], scope: &mut MSIINSTALLCONTEXT| unsafe {
        MsiEnumProductsExW(
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            MSIINSTALLCONTEXT_ALL.0 as u32,
            i,
            Some(found),
            Some(scope),
            PWSTR::null(),
            None,
        )
    };
    if crate::scan_task::cancelled() {
        return false;
    }
    let first_result = query(0, &mut found, &mut scope);
    if crate::scan_task::cancelled() {
        return false;
    }
    if record_only && first_result == windows::Win32::Foundation::ERROR_NO_MORE_ITEMS.0 {
        return true;
    }
    if first_result != 0 {
        return false;
    }
    let first = scope;
    if !String::from_utf16_lossy(&found[..38]).eq_ignore_ascii_case(id) {
        return false;
    }
    if crate::scan_task::cancelled()
        || query(1, &mut found, &mut scope) != windows::Win32::Foundation::ERROR_NO_MORE_ITEMS.0
        || crate::scan_task::cancelled()
    {
        return false;
    }
    let matches = match app.source.as_str() {
        "HKCU" => {
            first == MSIINSTALLCONTEXT_USERMANAGED || first == MSIINSTALLCONTEXT_USERUNMANAGED
        }
        "HKLM32" | "HKLM64" => first == MSIINSTALLCONTEXT_MACHINE,
        _ => false,
    };
    if !matches {
        return false;
    }
    let guid_key = app
        .registry_key
        .rsplit('\\')
        .next()
        .and_then(code)
        .is_some();
    if guid_key && !record_only {
        return true;
    }
    // A vendor-named key is not an independent product identity. Require
    // Installer's own location and a compatible version in this context.
    let property = |name| {
        if crate::scan_task::cancelled() {
            return Err(());
        }
        let mut buf = [0u16; 4096];
        let mut n = buf.len() as u32;
        let result = unsafe {
            MsiGetProductInfoExW(
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                first,
                name,
                PWSTR(buf.as_mut_ptr()),
                Some(&mut n),
            )
        };
        if crate::scan_task::cancelled() {
            return Err(());
        }
        property_text(result, n, &buf)
    };
    if record_only {
        return record_properties(
            app,
            guid_key,
            property(INSTALLPROPERTY_INSTALLLOCATION),
            property(INSTALLPROPERTY_VERSIONSTRING),
        );
    }
    let Ok(Some(location)) = property(INSTALLPROPERTY_INSTALLLOCATION) else {
        return false;
    };
    let Ok(actual) = crate::fsutil::local_directory_id(std::path::Path::new(&location)) else {
        return false;
    };
    let Ok(expected) =
        crate::fsutil::local_directory_id(std::path::Path::new(&app.install_location))
    else {
        return false;
    };
    actual == expected
        && (app.version.is_empty()
            || matches!(property(INSTALLPROPERTY_VERSIONSTRING), Ok(Some(version)) if version == app.version))
}

/// Distinct vendor programs are only interchangeable with independent proof
/// that both are local files of this installation and neither belongs to
/// another registration. A mixed Installer / vendor pair never qualifies.
pub(crate) fn companion(
    app: &InstalledApp,
    rows: Option<&[InstalledApp]>,
) -> Result<Vec<String>, ()> {
    use std::path::Path;
    let mut images = Vec::new();
    let mut quiet = Vec::new();
    for raw in [&app.uninstall_string, &app.quiet_uninstall_string] {
        if parse(raw).is_some() {
            return Err(());
        }
        let argv = split(raw).ok_or(())?;
        if !quiet.is_empty() && vendor_target(&quiet) != vendor_target(&argv) {
            return Err(());
        }
        let path = Path::new(argv.first().ok_or(())?);
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        {
            return Err(());
        }
        let pins = crate::fsutil::pin_local_scan_path(path).map_err(|_| ())?;
        let leaf = pins.last().ok_or(())?;
        if !crate::fsutil::pin_metadata(leaf).is_ok_and(|m| m.is_file()) {
            return Err(());
        }
        images.push((argv[0].clone(), leaf.file_identity().map_err(|_| ())?));
        quiet = argv;
    }
    let fresh;
    let rows = if let Some(rows) = rows {
        rows
    } else {
        let (raw, status) = crate::apps::scan_install_registrations();
        if status.status != crate::scan_contract::ScanStatus::Complete
            || !status.failed_roots.is_empty()
        {
            return Err(());
        }
        fresh = raw;
        &fresh
    };
    if !rows
        .iter()
        .any(|r| crate::protection::same_registration(app, r))
    {
        return Err(());
    }
    let owner = Path::new(&app.install_location);
    let id = crate::fsutil::local_directory_id(owner).map_err(|_| ())?;
    if !crate::safety::is_safe_fs(owner) {
        return Err(());
    }
    let others = crate::protection::Owners::from_rows(rows, Some(app), true);
    for (image, file) in images {
        let chain = crate::fsutil::path_id_chain(Path::new(&image)).map_err(|_| ())?;
        if !chain.contains(&id) || chain.last() != Some(&file) || others.verify(&image).is_err() {
            return Err(());
        }
        for row in rows {
            if crate::protection::same_registration(app, row)
                || crate::inventory::duplicate_views(app, row)
            {
                continue;
            }
            for command in [&row.uninstall_string, &row.quiet_uninstall_string] {
                let Some(exe) = split(command).and_then(|v| v.into_iter().next()) else {
                    continue;
                };
                if exe.eq_ignore_ascii_case(&image)
                    || (Path::new(&exe).is_absolute()
                        && crate::fsutil::path_id_chain(Path::new(&exe))
                            .is_ok_and(|ids| ids.last() == Some(&file)))
                {
                    return Err(());
                }
            }
        }
    }
    Ok(quiet)
}

#[test]
fn vendor_target_is_bound_before_handoff() {
    let temp = crate::test_support::TempDir::new("shared-vendor");
    let root = temp.subdir("First");
    let other = temp.subdir("Second");
    let image = root.join("uninstall.exe");
    std::fs::write(&image, b"inert fixture").unwrap();
    let cmd = format!("\"{}\"", image.display());
    let a = InstalledApp {
        name: "First".into(),
        source: "HKCU".into(),
        registry_key: "HKCU\\First".into(),
        publisher: "Example".into(),
        version: "1".into(),
        install_date: String::new(),
        display_icon: String::new(),
        install_location: root.display().to_string(),
        estimated_size_kb: 0,
        uninstall_string: format!("{cmd} --product=A"),
        quiet_uninstall_string: format!("{cmd} --product=A /S"),
    };
    let mut b = a.clone();
    b.name = "Second".into();
    b.registry_key = "HKCU\\Second".into();
    b.install_location = other.display().to_string();
    b.uninstall_string = format!("{cmd} --product=B");
    b.quiet_uninstall_string = format!("{cmd} --product=B /S");
    let log = temp.join("calls");
    let dispatch = |row: &InstalledApp, peer: Option<&InstalledApp>| {
        let mut rows = vec![row.clone()];
        rows.extend(peer.cloned());
        verify(row, Some(&rows)).ok()?;
        let args = crate::executor::build_uninstall_command(
            &row.uninstall_string,
            &row.quiet_uninstall_string,
            true,
        )
        .or_else(|| companion(row, Some(&rows)).ok())?;
        // Record only the selected target, never execute the image.
        use std::io::Write;
        let mut sink = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log)
            .unwrap();
        writeln!(sink, "{}", args[1..].join(" ")).unwrap();
        Some(())
    };
    for (left, right) in [
        ("--product=A", "--product=B /S"),
        ("/remove A", "/remove B /quiet"),
        ("--product=A", "/S"),
        ("A", "a /silent"),
        ("", "--product=B -s"),
        ("/remove A", "/remove A /remove B /S"),
    ] {
        let mut row = a.clone();
        row.uninstall_string = format!("{cmd} {left}");
        row.quiet_uninstall_string = format!("{cmd} {right}");
        for peer in [Some(&b), None] {
            assert!(dispatch(&row, peer).is_none(), "{left} vs {right}");
        }
        assert!(crate::executor::build_uninstall_command(
            &row.uninstall_string,
            &row.quiet_uninstall_string,
            false
        )
        .is_none());
    }
    #[cfg(windows)]
    {
        // The executable need not exist. Both spellings resolve to the same
        // fixed directory and this receiver only records verified arguments.
        let pinned = crate::regops::sys_tool("FixtureUninstaller.exe");
        assert!(!pinned.is_empty());
        let mut left = a.clone();
        let mut right = b.clone();
        left.uninstall_string = "FixtureUninstaller.exe --product=A".into();
        left.quiet_uninstall_string.clear();
        right.uninstall_string.clear();
        right.quiet_uninstall_string = format!("\"{pinned}\" --product=A /S");
        assert!(dispatch(&left, Some(&right)).is_none());
        assert!(dispatch(&right, Some(&left)).is_none());
        assert!(!log.exists());
        let mut different = right.clone();
        different.quiet_uninstall_string = format!("\"{pinned}\" --product=B /S");
        assert!(verify(&left, Some(&[left.clone(), different])).is_ok());
        let mut other_path = right.clone();
        other_path.quiet_uninstall_string = format!("{cmd} --product=A /S");
        assert!(verify(&left, Some(&[left.clone(), other_path])).is_ok());
        left.quiet_uninstall_string = right.quiet_uninstall_string.clone();
        assert!(resolve(&left.uninstall_string, &left.quiet_uninstall_string).is_ok());
        assert!(dispatch(&left, Some(&right)).is_none());
    }
    let mut ambiguous = b.clone();
    ambiguous.quiet_uninstall_string = a.quiet_uninstall_string.clone();
    assert!(dispatch(&a, Some(&ambiguous)).is_none());
    assert!(!log.exists());
    assert_eq!(dispatch(&a, Some(&b)), Some(()));
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "--product=A /S\n");
    // A single command has the same ownership requirement as a pair.
    for quiet_only in [false, true] {
        for conflicting in [true, false] {
            let mut single = a.clone();
            let product = if conflicting { "B" } else { "A" };
            single.uninstall_string = if quiet_only {
                String::new()
            } else {
                format!("{cmd} --product={product}")
            };
            single.quiet_uninstall_string = if quiet_only {
                format!("{cmd} --product={product} /quiet")
            } else {
                String::new()
            };
            let previous = std::fs::read_to_string(&log).unwrap();
            let outcome = dispatch(&single, Some(&b));
            let mut expected = previous;
            if conflicting {
                assert!(outcome.is_none());
            } else {
                assert_eq!(outcome, Some(()));
                expected.push_str(if quiet_only {
                    "--product=A /quiet\n"
                } else {
                    "--product=A\n"
                });
            }
            assert_eq!(std::fs::read_to_string(&log).unwrap(), expected);
            let reversed = [b.clone(), single.clone()];
            assert_eq!(verify(&single, Some(&reversed)).is_err(), conflicting);
            assert_eq!(verify(&b, Some(&reversed)).is_err(), conflicting);
        }
    }
    assert_eq!(std::fs::read(&image).unwrap(), b"inert fixture");
}

#[test]
fn distinct_programs_need_a_single_independent_owner() {
    let temp = crate::test_support::TempDir::new("vendor-owner");
    let install = temp.subdir("Product");
    let peer = temp.subdir("Other");
    let normal = install.join("remove.exe");
    let helper = install.join("quiet.exe");
    let alien = peer.join("remove.exe");
    for file in [&normal, &helper, &alien] {
        std::fs::write(file, b"fixture").unwrap();
    }
    let cmd = |p: &std::path::Path| format!("\"{}\"", p.display());
    let mut a = InstalledApp {
        name: "One".into(),
        source: "HKCU".into(),
        registry_key: "HKCU\\One".into(),
        publisher: "Example".into(),
        version: "1".into(),
        install_date: String::new(),
        display_icon: String::new(),
        install_location: install.display().to_string(),
        estimated_size_kb: 0,
        uninstall_string: cmd(&normal),
        quiet_uninstall_string: format!("{} /S", cmd(&helper)),
    };
    let mut b = a.clone();
    b.name = "Two".into();
    b.registry_key = "HKCU\\Two".into();
    b.install_location = peer.display().to_string();
    b.uninstall_string = cmd(&alien);
    b.quiet_uninstall_string = String::new();
    let rows = [a.clone(), b.clone()];
    assert_eq!(
        companion(&a, Some(&rows)).unwrap(),
        vec![helper.display().to_string(), "/S".to_string()]
    );
    assert!(verify(&a, Some(&rows)).is_ok());
    b.uninstall_string = cmd(&helper);
    assert!(verify(&a, Some(&[a.clone(), b.clone()])).is_err());
    b.uninstall_string = cmd(&alien);
    for (first, second) in [(&normal, &alien), (&alien, &normal)] {
        a.uninstall_string = cmd(first);
        a.quiet_uninstall_string = cmd(second);
        let rows = [a.clone(), b.clone()];
        assert!(verify(&a, Some(&rows)).is_err());
        assert!(companion(&a, Some(&rows)).is_err());
    }
}

fn verify_vendor(app: &InstalledApp, rows: Option<&[InstalledApp]>) -> Result<(), ()> {
    // resolve() already checked that a pair denotes one product. A single
    // field must prove the same independent ownership before handoff.
    let Some(command) = [&app.quiet_uninstall_string, &app.uninstall_string]
        .into_iter()
        .map(|raw| raw.trim())
        .find(|raw| !raw.is_empty())
    else {
        // Registrations without a vendor command remain available for review.
        return Ok(());
    };
    let selected = split(command).ok_or(())?;
    let image = selected.first().ok_or(())?;
    let target = vendor_target(&selected);
    let fresh;
    let rows = if let Some(rows) = rows {
        rows
    } else {
        let (raw, status) = crate::apps::scan_install_registrations();
        if status.status != crate::scan_contract::ScanStatus::Complete
            && status.failed_roots != [crate::apps::STORE_INVENTORY_ROOT]
        {
            return Err(());
        }
        fresh = raw;
        &fresh
    };
    let identity = |path: &str| {
        let resolved = resolve_uninstall_exe(path);
        let file = std::path::Path::new(&resolved);
        if !file.is_absolute() {
            return None;
        }
        crate::fsutil::path_id_chain(file).ok()?.last().copied()
    };
    let mut selected_id = None;
    for peer in rows {
        if crate::protection::same_registration(app, peer)
            || crate::inventory::duplicate_views(app, peer)
        {
            continue;
        }
        for raw in [&peer.uninstall_string, &peer.quiet_uninstall_string] {
            if raw.trim().is_empty() {
                continue;
            }
            let Some(argv) = split(raw) else { continue };
            let Some(exe) = argv.first() else { continue };
            if vendor_target(&argv) != target {
                continue;
            }
            if same_image(image, exe)
                || selected_id
                    .get_or_insert_with(|| identity(image))
                    .is_some_and(|id| identity(exe) == Some(id))
            {
                return Err(());
            }
        }
    }
    Ok(())
}

/// The confirmed registration binds both original fields. Re-resolve the same
/// pair under the launch lock, including the actual Installer scope.
pub(crate) fn verify(app: &InstalledApp, rows: Option<&[InstalledApp]>) -> Result<(), ()> {
    if crate::scan_task::cancelled() {
        return Err(());
    }
    let id = match registered(app) {
        Ok(Some(id)) => id,
        Ok(None) => return verify_vendor(app, rows),
        Err(()) => return companion(app, rows).map(|_| ()),
    };
    let fresh;
    let rows = if let Some(rows) = rows {
        rows
    } else {
        let (raw, status) = crate::apps::scan_install_registrations();
        if status.status != crate::scan_contract::ScanStatus::Complete
            || !status.failed_roots.is_empty()
        {
            return Err(());
        }
        fresh = raw;
        &fresh
    };
    let mut found = false;
    for row in rows {
        if crate::scan_task::cancelled() {
            return Err(());
        }
        if crate::protection::same_registration(app, row) {
            found = true;
        } else if !crate::inventory::duplicate_views(app, row) && claims_product(row, &id) {
            return Err(());
        }
    }
    (found && !crate::scan_task::cancelled() && unique_context(&id, app))
        .then_some(())
        .ok_or(())
}

/// Consult both actions even on a row which cannot itself be launched.
pub(crate) fn product_claims(row: &InstalledApp) -> impl Iterator<Item = String> + '_ {
    #[cfg(test)]
    if let Some(task) = lookup_probe::NEXT.take() {
        assert!(crate::scan_task::cancel(task).unwrap());
    }
    #[cfg(test)]
    lookup_probe::PARSED.set(lookup_probe::PARSED.get() + 1);
    code(row.registry_key.rsplit('\\').next().unwrap_or_default())
        .into_iter()
        .chain(
            [&row.uninstall_string, &row.quiet_uninstall_string]
                .into_iter()
                .filter_map(|s| parse(s))
                .flat_map(|p| p.codes),
        )
}

pub(crate) fn claims_product(row: &InstalledApp, id: &str) -> bool {
    product_claims(row).any(|code| code.eq_ignore_ascii_case(id))
}
/// `CommandLineToArgvW`-compatible splitting: honours doubled quotes (`""` → one
/// literal quote) and backslash-before-quote escapes (`\"`), which a naive quote toggle dropped.
pub(crate) fn split(s: &str) -> Option<Vec<String>> {
    let ch: Vec<char> = s.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut seen = false;
    let mut backs = 0usize;
    let mut i = 0usize;
    while i < ch.len() {
        let c = ch[i];
        if c == '\\' {
            backs += 1;
            i += 1;
            continue;
        }
        if c == '"' {
            if backs > 0 {
                cur.push_str(&"\\".repeat(backs / 2));
                if backs % 2 == 1 {
                    cur.push('"');
                    seen = true;
                } else {
                    in_quotes = !in_quotes;
                    seen = true;
                }
                backs = 0;
                i += 1;
                continue;
            }
            if in_quotes && ch.get(i + 1) == Some(&'"') {
                cur.push('"');
                seen = true;
                i += 2;
                continue;
            }
            in_quotes = !in_quotes;
            seen = true;
            i += 1;
            continue;
        }
        if (c == ' ' || c == '\t') && !in_quotes {
            if backs > 0 {
                cur.push_str(&"\\".repeat(backs));
                backs = 0;
            }
            if seen {
                out.push(std::mem::take(&mut cur));
                seen = false;
            }
            i += 1;
            continue;
        }
        if backs > 0 {
            cur.push_str(&"\\".repeat(backs));
            backs = 0;
        }
        cur.push(c);
        seen = true;
        i += 1;
    }
    if backs > 0 {
        cur.push_str(&"\\".repeat(backs));
    }
    if seen || !cur.is_empty() {
        out.push(cur);
    }
    (!in_quotes && !s.contains('\0')).then_some(out)
}

#[test]
#[ignore = "read-only verification of local Installer registrations"]
fn installed_product_scope_and_action_agree() {
    let (rows, _) = crate::apps::scan_install_registrations();
    let mut candidates = 0;
    let mut verified = 0;
    for app in &rows {
        if let Ok(Some(id)) = registered(app) {
            candidates += 1;
            if verify(app, Some(&rows)).is_ok() {
                verified += 1;
                let mut opposite = app.clone();
                opposite.source = if app.source == "HKCU" {
                    "HKLM64"
                } else {
                    "HKCU"
                }
                .into();
                assert!(!unique_context(&id, &opposite));
                let mut conflict = app.clone();
                conflict.registry_key = r"HKCU\{00000000-0000-0000-0000-000000000000}".into();
                assert!(registered(&conflict).is_err());
            } else {
                println!(
                    "rejected installer registration: key_has_code={} scope_and_location_match={}",
                    app.registry_key
                        .rsplit('\\')
                        .next()
                        .and_then(code)
                        .is_some(),
                    unique_context(&id, app)
                );
            }
        }
    }
    println!("registered={candidates} verified={verified}");
    assert!(verified > 0);
}

#[test]
fn installer_read_failure_is_distinct_from_a_successful_empty_property() {
    let app = InstalledApp {
        name: "Fixture".into(),
        source: "HKLM64".into(),
        version: "2".into(),
        publisher: "Vendor".into(),
        registry_key: r"HKLM64\Uninstall\{11111111-1111-1111-1111-111111111111}".into(),
        install_location: "C:\\Gone".into(),
        uninstall_string: String::new(),
        quiet_uninstall_string: String::new(),
        install_date: String::new(),
        display_icon: String::new(),
        estimated_size_kb: 0,
    };
    let location = || property_text(0, 7, &crate::fsutil::to_wide("C:\\Gone"));
    let version = || property_text(0, 1, &[50, 0]);
    let empty = || property_text(0, 0, &[0]);
    assert!(record_properties(&app, true, location(), version()));
    assert!(record_properties(&app, true, empty(), empty()));
    assert!(!record_properties(&app, false, empty(), version()));
    for result in [5, 234, 1605, 1608, 1610] {
        assert!(
            !record_properties(&app, true, property_text(result, 0, &[0]), version()),
            "{result}"
        );
        assert!(!record_properties(
            &app,
            true,
            location(),
            property_text(result, 0, &[0])
        ));
    }
    for (len, buf) in [(8, &[0, 0]), (2, &[50, 0]), (1, &[0xd800, 0]), (1, &[0, 0])] {
        assert!(!record_properties(
            &app,
            true,
            property_text(0, len, buf),
            version()
        ));
    }
    assert!(!record_properties(
        &app,
        true,
        location(),
        property_text(0, 1, &[51, 0])
    ));
}
