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
        let mut stops = BTreeMap::new();
        let (apps, state) = crate::apps::desktop_registrations(|view, stop| {
            stops.insert(view.to_owned(), stop);
        });
        let mut owners = Owners {
            incomplete: state.status != crate::scan_contract::ScanStatus::Complete
                || !state.failed_roots.is_empty(),
            ..Default::default()
        };
        for view in ["HKCU", "HKLM32", "HKLM64"] {
            if state.failed_roots.iter().any(|source| source == view) {
                owners.failures.push(Source {
                    kind: "installations",
                    view,
                    enumerated: apps.iter().filter(|app| app.source == view).count(),
                    stop: Some(stops.get(view).copied().unwrap_or(Stop {
                        at: 0,
                        reason: "unreadable",
                    })),
                    ..Default::default()
                });
            }
        }
        for app in apps {
            if crate::scan_task::cancelled() {
                break;
            }
            owners.registration_path(&app.install_location, true);
            let (icon, _) = crate::apps::parse_display_icon(&app.display_icon);
            for image in [
                Some(icon),
                crate::cliresidue::command_exe_path(&app.uninstall_string),
                crate::cliresidue::command_exe_path(&app.quiet_uninstall_string),
            ]
            .into_iter()
            .flatten()
            {
                owners.registration_path(&image, false);
            }
        }
        owners
    }
}

impl Owners {
    // This index is read-only. Resolve standard folder variables only in
    // registration paths. Never substitute data in the command being tested.
    fn registration_path(&mut self, raw: &str, directory: bool) {
        let raw = raw.trim().trim_matches('"').replace('/', "\\");
        if raw.starts_with('\\') || raw.split('\\').any(|part| part == "..") {
            return;
        }
        let mut path = String::new();
        let mut remaining = raw.as_str();
        while let Some((prefix, tail)) = remaining.split_once('%') {
            let Some((name, rest)) = tail.split_once('%') else {
                break;
            };
            path.push_str(prefix);
            let variable = format!("%{name}%");
            if matches!(
                name.to_ascii_lowercase().as_str(),
                "systemdrive"
                    | "systemroot"
                    | "windir"
                    | "programfiles"
                    | "programfiles(x86)"
                    | "programw6432"
                    | "commonprogramfiles"
                    | "commonprogramfiles(x86)"
                    | "commonprogramw6432"
                    | "programdata"
                    | "allusersprofile"
                    | "userprofile"
                    | "localappdata"
                    | "appdata"
                    | "public"
            ) {
                path.push_str(&crate::regops::expand_env_string(&variable));
            } else {
                path.push_str(&variable);
            }
            remaining = rest;
        }
        path.push_str(remaining);
        let path = path.replace('/', "\\");
        if path.starts_with('\\') || path.split('\\').any(|part| part == "..") {
            return;
        }
        let cleaned = path
            .split('\\')
            .filter(|part| !part.is_empty() && *part != ".")
            .collect::<Vec<_>>()
            .join("\\");
        let path = cleaned.as_str();
        if path.matches('%').count() >= 2 {
            // Unknown variables may span components. Keep every literal,
            // including the drive and the text on either side of the variable.
            let key = crate::inventory::normalized(path);
            let mut parts = vec![];
            let mut rest = key.as_str();
            while let Some((prefix, tail)) = rest.split_once('%') {
                let Some((_, after)) = tail.split_once('%') else {
                    break;
                };
                parts.push(prefix.to_owned());
                rest = after;
            }
            parts.push(rest.to_owned());
            if parts.iter().any(|part| !part.is_empty()) {
                self.possible.insert((directory, parts));
            }
        } else if directory {
            if let Some(dir) = crate::fsutil::local_drive_candidate(path).filter(|p| p.len() > 3) {
                self.roots.insert(crate::inventory::normalized(&dir));
            }
        } else if let Ok(image) = direct(path, false) {
            self.images.insert(crate::inventory::normalized(&image));
        }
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

// A failed read makes the entry inconclusive, but it must not discard
// another field's path, identity or positive evidence of indirection.
struct Evidence<'a, P> {
    probe: &'a P,
    error: Option<&'static str>,
}

impl<P: Probe> Evidence<'_, P> {
    fn value(&mut self, key: &str, name: &str) -> Option<Value> {
        self.probe.read_value(key, name).unwrap_or_else(|reason| {
            self.error.get_or_insert(reason);
            None
        })
    }

    fn service(&mut self, key: &str) -> bool {
        let mut found = self.value(key, "LocalService").is_some();
        if let Some(value) = self.value(key, "AppID") {
            if let Some(id) = crate::msiconsistency::normalize_product_code(&value.text) {
                for view in VIEWS {
                    let key = format!(r"{view}\Software\Classes\AppID\{id}");
                    found |= self.value(&key, "LocalService").is_some();
                }
            } else {
                self.error.get_or_insert("ambiguous");
            }
        }
        found
    }

    fn finish(self, mut item: Candidate, indirect: Option<&'static str>) -> Candidate {
        item.read_error = self.error;
        item.reason = indirect.or(self.error).or(item.reason);
        item
    }
}

pub(super) fn read(
    probe: &impl Probe,
    kind: &'static str,
    root: &str,
    id: &str,
) -> Option<Candidate> {
    if kind == "compat_store" {
        return Some(Candidate::resolve(kind, root, id, false, None));
    }
    let base = format!(r"{root}\{id}");
    let mut fields = Evidence { probe, error: None };
    if kind == "com" {
        crate::msiconsistency::normalize_product_code(id)?;
        let key = format!(r"{base}\LocalServer32");
        let cmd = fields.value(&key, "");
        let server = fields.value(&key, "ServerExecutable");
        let service = fields.service(&base);
        if cmd.is_none() && server.is_none() && !service && fields.error.is_none() {
            return None;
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
        return Some(fields.finish(item, service.then_some("service")));
    }
    let class = if kind == "applications" {
        "applications"
    } else if fields.value(&base, "URL Protocol").is_some() {
        "url_protocol"
    } else if fields.error.is_some() {
        kind
    } else {
        "open_command"
    };
    let key = format!(r"{base}\shell\open\command");
    let command = fields.value(&key, "");
    let delegate = fields.value(&key, "DelegateExecute").is_some();
    let dde = fields
        .value(&format!(r"{base}\shell\open\ddeexec"), "")
        .is_some();
    let indirect = delegate || dde;
    let item = match command {
        Some(cmd) => Candidate::resolve(class, &key, &cmd.text, true, cmd.identity),
        None if indirect || class == "url_protocol" || fields.error.is_some() => {
            Candidate::unknown(class, &key, "ambiguous")
        }
        None => return None,
    };
    Some(fields.finish(item, indirect.then_some("host")))
}
