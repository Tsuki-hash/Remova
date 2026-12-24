//! Short-lived read-only window identity. No raw PID, handle or caller path crosses IPC.
mod native;
use crate::manage::window_run;
use crate::{
    apps, folder_references,
    install_comparison::{self, Comparison},
    inventory, protection, scan_task,
};
use native::Candidate;
use serde::Serialize;
use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

const EXPIRED: &str = "window:expired";
const CHANGED: &str = "window:changed";
const TTL: Duration = Duration::from_secs(15 * 60);
#[derive(Clone)]
struct Target {
    id: String,
    marker: String,
    view: Comparison,
    app: Option<apps::InstalledApp>,
}
struct Session {
    opening: String,
    id: String,
    started: Instant,
    scan_id: u32,
    candidates: Vec<Candidate>,
    selected: Option<Target>,
    entries: Vec<window_run::Permit>,
    timer: Option<std::thread::Thread>,
}
impl Drop for Session {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.unpark();
        }
    }
}
struct State {
    session: Option<Session>,
    revoked: VecDeque<String>,
}
static STATE: Mutex<State> = Mutex::new(State {
    session: None,
    revoked: VecDeque::new(),
});

impl State {
    fn close(&mut self, opening: &str, session_id: Option<&str>) -> Option<u32> {
        if !opening.is_empty() && opening.len() <= 80 && !self.revoked.iter().any(|s| s == opening)
        {
            if self.revoked.len() >= 128 {
                self.revoked.pop_front();
            }
            self.revoked.push_back(opening.to_owned());
        }
        if self
            .session
            .as_ref()
            .is_some_and(|s| s.opening == opening || Some(s.id.as_str()) == session_id)
        {
            return self.session.take().map(|s| s.scan_id);
        }
        None
    }
    fn active(&mut self, id: &str) -> Result<&mut Session, String> {
        self.session
            .as_mut()
            .filter(|s| s.id == id && s.started.elapsed() < TTL)
            .ok_or(EXPIRED.into())
    }
}
fn with_session<T>(
    id: &str,
    work: impl FnOnce(&mut Session) -> Result<T, String>,
) -> Result<T, String> {
    let mut state = STATE.lock().map_err(|_| EXPIRED)?;
    work(state.active(id)?)
}
fn cancel(scan: Option<u32>) {
    if let Some(scan) = scan.filter(|&i| i != 0) {
        let _ = scan_task::cancel(scan);
    }
}
pub(super) fn reset() {
    let scan = STATE
        .lock()
        .ok()
        .and_then(|mut state| state.session.take().map(|s| s.scan_id));
    cancel(scan);
}
#[tauri::command]
pub(crate) fn begin_window_inspection(opening: String) -> Result<String, String> {
    if opening.is_empty() || opening.len() > 80 {
        return Err(EXPIRED.into());
    }
    let mut state = STATE.lock().map_err(|_| EXPIRED)?;
    if state.revoked.contains(&opening) {
        return Err(EXPIRED.into());
    }
    let id = inventory::token()?;
    let expires = id.clone();
    let timer = std::thread::Builder::new()
        .name("window-expiration".into())
        .spawn(move || {
            std::thread::park_timeout(TTL);
            let scan = STATE
                .lock()
                .ok()
                .and_then(|mut state| state.close("", Some(&expires)));
            cancel(scan);
        })
        .map_err(|_| EXPIRED)?;
    let previous = state.session.replace(Session {
        opening,
        id: id.clone(),
        started: Instant::now(),
        scan_id: 0,
        candidates: vec![],
        selected: None,
        entries: vec![],
        timer: Some(timer.thread().clone()),
    });
    drop(state);
    cancel(previous.map(|s| s.scan_id));
    Ok(id)
}
#[tauri::command]
pub(crate) fn close_window_inspection(opening: String, session_id: Option<String>) {
    let scan = STATE
        .lock()
        .ok()
        .and_then(|mut state| state.close(&opening, session_id.as_deref()));
    cancel(scan);
}

#[derive(Serialize)]
pub(crate) struct WindowRow {
    id: String,
    label: String,
    title: Option<String>,
    denied: bool,
}
#[derive(Serialize)]
pub(crate) struct Listing {
    items: Vec<WindowRow>,
    omitted: usize,
}
fn publish(id: &str, scan: u32, items: Vec<Candidate>, omitted: usize) -> Result<Listing, String> {
    let mut counts = HashMap::new();
    for item in &items {
        *counts.entry(item.label().to_lowercase()).or_insert(0) += 1;
    }
    let rows = items
        .iter()
        .map(|item| {
            let label = item.label();
            let title =
                (counts[&label.to_lowercase()] > 1 && !label.is_empty()).then(|| item.title());
            WindowRow {
                id: item.id.clone(),
                label,
                title,
                denied: item.image.is_none(),
            }
        })
        .collect();
    with_session(id, |s| {
        if s.scan_id != scan || scan_task::cancelled() {
            return Err(CHANGED.into());
        }
        s.candidates = items;
        Ok(Listing {
            items: rows,
            omitted,
        })
    })
}
async fn run<T: Send + 'static>(
    session_id: String,
    scan_id: u32,
    work: impl FnOnce(&str) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || {
        scan_task::run_scoped(scan_id, "window-target", || {
            with_session(&session_id, |s| {
                if s.scan_id >= scan_id {
                    return Err(CHANGED.into());
                }
                s.entries.clear();
                s.scan_id = scan_id;
                Ok(())
            })?;
            let result = work(&session_id)?;
            with_session(&session_id, |s| {
                if s.scan_id == scan_id {
                    Ok(result)
                } else {
                    Err(CHANGED.into())
                }
            })
        })
    })
    .await
    .map_err(|_| EXPIRED)??
}
#[tauri::command]
pub(crate) async fn list_visible_windows(
    session_id: String,
    scan_id: u32,
    current: Option<bool>,
) -> Result<Listing, String> {
    run(session_id, scan_id, move |id| {
        // A pick may have committed before its cancelled reply was discarded.
        // Use the newer scan number as a fence and preserve the opaque IDs.
        if current == Some(true) {
            let items = with_session(id, |s| Ok(s.candidates.clone()))?;
            return publish(id, scan_id, items, 0);
        }
        with_session(id, |s| {
            s.candidates.clear();
            s.selected = None;
            Ok(())
        })?;
        let (items, omitted) = native::list(None)?;
        publish(id, scan_id, items, omitted)
    })
    .await
}
#[tauri::command]
pub(crate) async fn pick_window(
    window: tauri::WebviewWindow,
    session_id: String,
    scan_id: u32,
) -> Result<WindowRow, String> {
    let owner = window.hwnd().map_err(|_| "window:picker")?.0 as isize;
    run(session_id, scan_id, move |id| {
        with_session(id, |s| {
            s.selected = None;
            Ok(())
        })?;
        let row = native::picker::pick(owner, || {
            with_session(id, |s| Ok(s.scan_id == scan_id)).unwrap_or(false)
        })?;
        let display = WindowRow {
            id: row.id.clone(),
            label: row.label(),
            title: None,
            denied: false,
        };
        with_session(id, |s| {
            if s.scan_id != scan_id || scan_task::cancelled() {
                return Err(CHANGED.into());
            }
            prepend_pick(&mut s.candidates, row);
            Ok(display)
        })
    })
    .await
}
// Match the displayed order: newest pick first, then the first 256
// rows of the previous list. Evict only the last visible ID.
fn prepend_pick<T>(candidates: &mut Vec<T>, picked: T) {
    candidates.insert(0, picked);
    candidates.truncate(257);
}

fn candidate(s: &Session, id: &str) -> Result<Candidate, String> {
    s.candidates
        .iter()
        .find(|c| c.id == id)
        .cloned()
        .ok_or(CHANGED.into())
}
#[tauri::command]
pub(crate) async fn window_candidate_icon(
    session_id: String,
    candidate_id: String,
) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let row = with_session(&session_id, |s| candidate(s, &candidate_id))?;
        let image = row.check()?;
        let icon = crate::icon::extract_icon_png(&image.path, true);
        with_session(&session_id, |s| candidate(s, &candidate_id))?.check()?;
        Ok(icon.map(|bytes| {
            format!(
                "data:image/png;base64,{}",
                crate::base64_light::b64_encode(&bytes)
            )
        }))
    })
    .await
    .map_err(|_| EXPIRED)?
}
fn marker() -> Result<String, String> {
    Ok(format!(
        "{}:{}",
        crate::sysops::current_user_sid().ok_or(CHANGED)?,
        inventory::visibility()?.1
    ))
}
impl Target {
    fn read(row: &Candidate) -> Result<Self, String> {
        let original = marker()?;
        let path = &row.check()?.path;
        let view = install_comparison::compare(None, Some(path))?;
        let app = view
            .app_key
            .as_deref()
            .map(|key| apps::current_app(key).ok_or(CHANGED))
            .transpose()?;
        if original != marker()? {
            return Err(CHANGED.into());
        }
        row.check()?;
        Ok(Self {
            id: row.id.clone(),
            marker: original,
            view,
            app,
        })
    }
    fn same(&self, now: &Self) -> bool {
        self.id == now.id
            && self.marker == now.marker
            && self.view == now.view
            && match (&self.app, &now.app) {
                (None, None) => true,
                (Some(old), Some(new)) => protection::same_registration(old, new),
                _ => false,
            }
    }
}

#[derive(Serialize)]
pub(crate) struct Inspection {
    candidate_id: String,
    image_path: String,
    #[serde(flatten)]
    view: Comparison,
}
fn inspect(id: &str, scan: u32, candidate_id: &str, recheck: bool) -> Result<Inspection, String> {
    let (row, previous) = with_session(id, |s| {
        if s.scan_id != scan {
            return Err(CHANGED.into());
        }
        let old = if recheck {
            s.selected.clone()
        } else {
            s.selected.take()
        };
        Ok((candidate(s, candidate_id)?, old))
    })?;
    if recheck && !previous.as_ref().is_some_and(|old| old.id == candidate_id) {
        return Err(CHANGED.into());
    }
    let target = Target::read(&row)?;
    if recheck && !previous.is_some_and(|old| old.same(&target)) {
        return Err(CHANGED.into());
    }
    let result = Inspection {
        candidate_id: row.id.clone(),
        image_path: row.check()?.path.clone(),
        view: target.view.clone(),
    };
    with_session(id, |s| {
        if s.scan_id != scan || scan_task::cancelled() {
            return Err(CHANGED.into());
        }
        s.selected = Some(target);
        Ok(result)
    })
}
#[tauri::command]
pub(crate) async fn inspect_window_target(
    session_id: String,
    candidate_id: String,
    scan_id: u32,
    recheck: bool,
) -> Result<Inspection, String> {
    run(session_id, scan_id, move |id| {
        inspect(id, scan_id, &candidate_id, recheck)
    })
    .await
}
#[tauri::command]
pub(crate) async fn window_folder_references(
    session_id: String,
    candidate_id: String,
    scan_id: u32,
) -> Result<folder_references::FolderReferences, String> {
    run(session_id, scan_id, move |id| {
        let view = inspect(id, scan_id, &candidate_id, true)?;
        if !matches!(view.view.state, "unregistered" | "ambiguous") {
            return Err(CHANGED.into());
        }
        let dir = Path::new(&view.image_path)
            .parent()
            .and_then(Path::to_str)
            .ok_or(CHANGED)?;
        let (rules, stamp) = inventory::visibility()?;
        let result = folder_references::for_window(dir, &rules)?;
        if stamp != inventory::visibility()?.1 {
            return Err(CHANGED.into());
        }
        with_session(id, |s| candidate(s, &candidate_id))?.check()?;
        Ok(result)
    })
    .await
}

#[tauri::command]
pub(crate) async fn window_startup_entries(
    session_id: String,
    candidate_id: String,
    scan_id: u32,
) -> Result<window_run::Listing, String> {
    run(session_id, scan_id, move |id| {
        let info = inspect(id, scan_id, &candidate_id, true)?;
        if info.view.state != "matched" {
            return Err(CHANGED.into());
        }
        let row = with_session(id, |s| candidate(s, &candidate_id))?;
        let image = row.check()?;
        let (list, entries) = window_run::lookup(&image.path, image.file)?;
        row.check()?;
        with_session(id, |s| {
            if s.scan_id != scan_id || scan_task::cancelled() {
                return Err(CHANGED.into());
            }
            s.entries = entries;
            Ok(list)
        })
    })
    .await
}
#[tauri::command]
pub(crate) async fn set_window_startup_enabled(
    session_id: String,
    candidate_id: String,
    entry_id: String,
    enabled: bool,
) -> Result<window_run::Outcome, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (row, prior, scan, permit) = with_session(&session_id, |s| {
            let row = candidate(s, &candidate_id)?;
            let previous = s
                .selected
                .as_ref()
                .filter(|t| t.id == candidate_id && t.view.state == "matched")
                .ok_or(CHANGED)?
                .clone();
            let permit = std::mem::take(&mut s.entries)
                .into_iter()
                .find(|p| p.id == entry_id)
                .ok_or(CHANGED)?;
            Ok((row, previous, s.scan_id, permit))
        })?;
        crate::manage::ensure_writable()?;
        if !prior.same(&Target::read(&row)?) {
            return Err(CHANGED.into());
        }
        let valid = || {
            row.check().is_ok()
                && marker().is_ok_and(|stamp| stamp == prior.marker)
                && with_session(&session_id, |s| {
                    Ok(s.scan_id == scan && s.selected.as_ref().is_some_and(|t| prior.same(t)))
                })
                .unwrap_or(false)
        };
        Ok(window_run::apply(permit, enabled, valid))
    })
    .await
    .map_err(|_| "startup:unconfirmed")?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picking_twice_keeps_every_visible_candidate() {
        for count in [255, 256] {
            let mut rows: Vec<_> = (0..count).collect();
            prepend_pick(&mut rows, 300);
            prepend_pick(&mut rows, 301);
            assert_eq!(&rows[..2], &[301, 300]);
            assert_eq!(rows[2..], (0..255).collect::<Vec<_>>());
        }
    }

    #[test]
    fn cancelled_openings_and_replaced_sessions_cannot_publish() {
        let opening = inventory::token().unwrap();
        close_window_inspection(opening.clone(), None);
        assert!(begin_window_inspection(opening).is_err());
        let a = inventory::token().unwrap();
        let first = begin_window_inspection(a.clone()).unwrap();
        let unrelated = scan_task::begin().unwrap();
        let owned = scan_task::begin().unwrap();
        with_session(&first, |s| {
            s.scan_id = owned;
            Ok(())
        })
        .unwrap();
        let b = inventory::token().unwrap();
        let second = begin_window_inspection(b.clone()).unwrap();
        assert!(scan_task::progress(owned).is_none());
        assert!(scan_task::progress(unrelated).is_some());
        close_window_inspection(a, Some(first.clone()));
        assert!(publish(&first, owned, vec![], 0).is_err());
        assert!(with_session(&second, |s| candidate(s, "forged")).is_err());
        with_session(&second, |s| {
            s.started -= TTL;
            Ok(())
        })
        .unwrap();
        assert!(with_session(&second, |_| Ok(())).is_err());
        close_window_inspection(b, Some(second));
        assert!(scan_task::cancel(unrelated).unwrap());
    }
}
