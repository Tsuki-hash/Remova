//! One command grammar, two consumers. Conflicting evidence can veto an
//! inventory match, but can never be promoted to an executable action.
use crate::apps::InstalledApp;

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
    while let Some(arg) = args.next() {
        let lower = arg.to_ascii_lowercase();
        let Some(body) = lower.strip_prefix(['/', '-']) else {
            // Installer properties cannot supply an action or an executable.
            valid &= lower.split_once('=').is_some_and(|(k, _)| {
                !k.is_empty() && k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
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
        } else if body.starts_with(['x', 'i']) || matches!(body, "uninstall" | "package") {
            let is_x = body.starts_with('x');
            product.uninstall |= is_x && lower.starts_with('/');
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
            if let Some(id) = id {
                product.codes.push(id);
            } else {
                valid = false;
            }
            valid &= lower.starts_with('/') && !matches!(body, "uninstall" | "package");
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
                | "qr"
                | "qf"
                | "norestart"
                | "promptrestart"
                | "forcerestart"
        ) {
            valid = false;
        }
    }
    product.valid = valid && actions == 1;
    Some(product)
}

pub(crate) fn resolve(normal: &str, quiet: &str) -> Result<Option<String>, ()> {
    let mut target = None;
    let mut other = false;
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
            other = true;
        }
    }
    if other && target.is_some() {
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

fn unique_context(id: &str, app: &InstalledApp) -> bool {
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
    if query(0, &mut found, &mut scope) != 0 {
        return false;
    }
    let first = scope;
    if !String::from_utf16_lossy(&found[..38]).eq_ignore_ascii_case(id) {
        return false;
    }
    if query(1, &mut found, &mut scope) != windows::Win32::Foundation::ERROR_NO_MORE_ITEMS.0 {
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
    if app
        .registry_key
        .rsplit('\\')
        .next()
        .and_then(code)
        .is_some()
    {
        return true;
    }
    // A vendor-named key is not an independent product identity. Require
    // Installer's own location and a compatible version in this context.
    let property = |name| {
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
        (result == 0 && n > 0 && n < buf.len() as u32)
            .then(|| String::from_utf16_lossy(&buf[..n as usize]))
    };
    let Some(location) = property(INSTALLPROPERTY_INSTALLLOCATION) else {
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
            || property(INSTALLPROPERTY_VERSIONSTRING).as_ref() == Some(&app.version))
}

/// The confirmed registration binds both original fields. Re-resolve the same
/// pair under the launch lock, including the actual Installer scope.
pub(crate) fn verify(app: &InstalledApp, rows: Option<&[InstalledApp]>) -> Result<(), ()> {
    let Some(id) = registered(app)? else {
        return Ok(());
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
    if !rows
        .iter()
        .any(|row| crate::protection::same_registration(app, row))
        || rows.iter().any(|row| {
            if crate::protection::same_registration(app, row)
                || crate::inventory::duplicate_views(app, row)
            {
                return false;
            }
            code(row.registry_key.rsplit('\\').next().unwrap_or_default()).as_ref() == Some(&id)
                || [&row.uninstall_string, &row.quiet_uninstall_string]
                    .into_iter()
                    .filter_map(|s| parse(s))
                    .any(|v| v.codes.contains(&id))
        })
    {
        return Err(());
    }
    unique_context(&id, app).then_some(()).ok_or(())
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
