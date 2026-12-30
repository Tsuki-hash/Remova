//! The only host adapter for shell diagnostics. Read raw values and bounded
//! local metadata. No shell resolution, command execution or COM activation.
use super::*;

pub(super) struct Local;
impl Probe for Local {
    fn names(
        &self,
        root: &str,
        values: bool,
        deadline: Instant,
    ) -> crate::regscan::Reading<String> {
        crate::regscan::diagnostic_names(root, values, ENUM_LIMIT, || Instant::now() >= deadline)
    }
    fn value(&self, key: &str, name: &str) -> Result<Option<Value>, &'static str> {
        crate::regscan::diagnostic_value(key, name)
    }
    fn target(&self, path: &str) -> Option<bool> {
        if !crate::apps::fixed_local_install_path(path) {
            return None;
        }
        match crate::fsutil::scan_path_metadata(Path::new(path)) {
            Ok(m) if m.is_file() => Some(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(false),
            _ => None,
        }
    }
    fn owners(&self) -> Owners {
        let (apps, state) = crate::apps::desktop_registrations();
        let mut owners = Owners {
            incomplete: state.status != crate::scan_contract::ScanStatus::Complete
                || !state.failed_roots.is_empty(),
            ..Default::default()
        };
        for app in apps {
            if crate::scan_task::cancelled() {
                break;
            }
            let dir = app.install_location.trim().trim_matches('"');
            if let Some(path) = crate::fsutil::local_drive_candidate(dir) {
                if path.len() > 3 {
                    owners.roots.insert(crate::inventory::normalized(&path));
                }
            }
            let (icon, _) = crate::apps::parse_display_icon(&app.display_icon);
            for image in [
                Some(icon),
                crate::cliresidue::command_exe_path(&app.uninstall_string),
                crate::cliresidue::command_exe_path(&app.quiet_uninstall_string),
            ]
            .into_iter()
            .flatten()
            {
                if let Ok(target) = direct(&image, false) {
                    owners.images.insert(crate::inventory::normalized(&target));
                }
            }
        }
        owners
    }
}

pub(super) fn direct(raw: &str, command: bool) -> Result<String, &'static str> {
    let raw = raw.trim();
    let target = if let Some(quoted) = raw.strip_prefix('"') {
        let (target, rest) = quoted.split_once('"').ok_or("ambiguous")?;
        if (!command && !rest.is_empty())
            || (!rest.is_empty() && !rest.starts_with(char::is_whitespace))
        {
            return Err("ambiguous");
        }
        target
    } else if command {
        raw.split_whitespace().next().ok_or("ambiguous")?
    } else {
        raw
    };
    if target.contains('%') {
        return Err("variable");
    }
    if target.starts_with(r"\\") || target.starts_with("//") {
        return Err("remote");
    }
    if target.trim() != target || target.contains('"') || target.chars().any(char::is_control) {
        return Err("ambiguous");
    }
    let path = crate::fsutil::local_drive_candidate(target).ok_or("ambiguous")?;
    if path[3..].split('\\').any(|p| {
        p.is_empty()
            || p.contains(':')
            || p.ends_with(['.', ' '])
            || p.contains(['*', '?', '<', '>', '|'])
    }) {
        return Err("ambiguous");
    }
    let lower = path.to_ascii_lowercase();
    if !lower.ends_with(".exe") {
        return Err("ambiguous");
    }
    let leaf = lower.rsplit('\\').next().unwrap_or_default();
    if matches!(
        leaf,
        "rundll32.exe"
            | "regsvr32.exe"
            | "cmd.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "wscript.exe"
            | "cscript.exe"
            | "mshta.exe"
            | "dllhost.exe"
            | "svchost.exe"
            | "msiexec.exe"
            | "explorer.exe"
            | "java.exe"
            | "javaw.exe"
            | "python.exe"
            | "pythonw.exe"
            | "dotnet.exe"
            | "werfault.exe"
            | "runtimebroker.exe"
            | "applicationframehost.exe"
            | "conhost.exe"
            | "node.exe"
    ) || lower.contains(r"\windowsapps\")
    {
        return Err("host");
    }
    Ok(path)
}

fn service(probe: &impl Probe, key: &str) -> Result<bool, &'static str> {
    if probe.read_value(key, "LocalService")?.is_some() {
        return Ok(true);
    }
    let Some(id) = probe.read_value(key, "AppID")? else {
        return Ok(false);
    };
    let id = crate::msiconsistency::normalize_product_code(&id.text).ok_or("ambiguous")?;
    // A CLSID and its activation AppID can be observed in different
    // merged Classes views. Never infer absence from just the CLSID view.
    for view in VIEWS {
        if probe
            .read_value(
                &format!(r"{view}\Software\Classes\AppID\{id}"),
                "LocalService",
            )?
            .is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn read(
    probe: &impl Probe,
    kind: &'static str,
    root: &str,
    id: &str,
) -> Result<Option<Candidate>, &'static str> {
    if kind == "compat_store" {
        return Ok(Some(Candidate::resolve(kind, root, id, false, None)));
    }
    let base = format!(r"{root}\{id}");
    if kind == "com" {
        if crate::msiconsistency::normalize_product_code(id).is_none() {
            return Ok(None);
        }
        let key = format!(r"{base}\LocalServer32");
        // Each value is independent evidence. Preserve a readable target
        // even when a sibling value or the service override cannot be read.
        let cmd = probe.read_value(&key, "");
        let server = probe.read_value(&key, "ServerExecutable");
        let service = service(probe, &base);
        let error = cmd
            .as_ref()
            .err()
            .or(server.as_ref().err())
            .or(service.as_ref().err())
            .copied();
        let cmd = cmd.ok().flatten();
        let server = server.ok().flatten();
        let override_service = service.unwrap_or(false);
        if cmd.is_none() && server.is_none() && !override_service && error.is_none() {
            return Ok(None);
        }
        let mut item = match cmd {
            Some(cmd) => Candidate::resolve("com", &key, &cmd.text, true, cmd.identity),
            None => Candidate::unknown("com", &key, "ambiguous"),
        };
        if let Some(server) = server {
            match direct(&server.text, false) {
                Ok(target)
                    if crate::inventory::normalized(&target)
                        != crate::inventory::normalized(&item.target) =>
                {
                    if !item.target.is_empty() {
                        item.reason = Some("conflict")
                    }
                    item.alternate = Some(target);
                }
                Err(reason) => item.reason = Some(reason),
                _ => {}
            }
        }
        item.read_error = error;
        item.reason = if override_service {
            Some("service")
        } else {
            error.or(item.reason)
        };
        return Ok(Some(item));
    }
    let class = if kind == "applications" {
        "applications"
    } else if probe.read_value(&base, "URL Protocol")?.is_some() {
        "url_protocol"
    } else {
        "open_command"
    };
    let key = format!(r"{base}\shell\open\command");
    let command = probe.read_value(&key, "")?;
    let indirect = probe.read_value(&key, "DelegateExecute")?.is_some()
        || probe
            .read_value(&format!(r"{base}\shell\open\ddeexec"), "")?
            .is_some();
    let Some(command) = command else {
        return Ok(if indirect {
            Some(Candidate::unknown(class, &key, "host"))
        } else if class == "url_protocol" {
            Some(Candidate::unknown(class, &key, "ambiguous"))
        } else {
            None
        });
    };
    let mut item = Candidate::resolve(class, &key, &command.text, true, command.identity);
    if indirect {
        item.reason = Some("host");
    }
    Ok(Some(item))
}
