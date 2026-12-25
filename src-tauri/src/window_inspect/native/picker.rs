//! The initiating WebView owns pointer capture. No global input hook, injected
//! click, process activation or screenshot. The four edge windows live here.
use super::*;
use std::time::{Duration, Instant};
use windows::{
    core::w,
    Win32::{
        Foundation::{COLORREF, POINT},
        Graphics::Gdi::{CreateRectRgn, DeleteObject, GetWindowRgn, SetWindowRgn, HRGN},
        UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON},
    },
};

const FALLBACK: &str = "window:picker";
struct Outline(Vec<HWND>);
impl Drop for Outline {
    fn drop(&mut self) {
        for h in self.0.drain(..) {
            unsafe {
                let _ = DestroyWindow(h);
            }
        }
    }
}
impl Outline {
    fn new() -> Result<Self, String> {
        let mut outline = Self(vec![]);
        for _ in 0..4 {
            unsafe {
                // STATIC/SS_BLACKRECT with a contrasting one-pixel border.
                let h = CreateWindowExW(
                    WS_EX_TRANSPARENT
                        | WS_EX_NOACTIVATE
                        | WS_EX_TOPMOST
                        | WS_EX_LAYERED
                        | WS_EX_TOOLWINDOW,
                    w!("STATIC"),
                    w!(""),
                    WS_POPUP | WS_BORDER | WINDOW_STYLE(4),
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    None,
                    None,
                )
                .map_err(|_| FALLBACK)?;
                outline.0.push(h);
                SetLayeredWindowAttributes(h, COLORREF(0), 224, LWA_ALPHA).map_err(|_| FALLBACK)?;
            }
        }
        Ok(outline)
    }
    fn show(&self, rect: Option<RECT>) -> Result<(), String> {
        let Some(r) = rect else {
            for &h in &self.0 {
                unsafe {
                    let _ = ShowWindow(h, SW_HIDE);
                }
            }
            return Ok(());
        };
        let width = r
            .right
            .checked_sub(r.left)
            .filter(|n| *n > 0)
            .ok_or(FALLBACK)?;
        let height = r
            .bottom
            .checked_sub(r.top)
            .filter(|n| *n > 0)
            .ok_or(FALLBACK)?;
        let d = 4.min(width).min(height);
        for (&h, (x, y, w, b)) in self.0.iter().zip([
            (r.left, r.top, width, d),
            (r.left, r.bottom - d, width, d),
            (r.left, r.top, d, height),
            (r.right - d, r.top, d, height),
        ]) {
            unsafe {
                SetWindowPos(h, HWND_TOPMOST, x, y, w, b, SWP_NOACTIVATE | SWP_SHOWWINDOW)
                    .map_err(|_| FALLBACK)?;
            }
        }
        Ok(())
    }
}
// Hide the entire native frame from painting and hit testing, without hiding
// the WebView itself. Minimizing or deactivating it breaks pointer capture.
// SetWindowRgn takes ownership of a region only on success.
struct PickerMask {
    owner: HWND,
    previous: HRGN,
}
impl PickerMask {
    fn owns_window(owner: HWND) -> bool {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(owner, Some(&mut pid)) != 0 && pid == std::process::id() }
    }
    fn apply(owner: HWND) -> Result<Self, String> {
        unsafe {
            if !Self::owns_window(owner) {
                return Err(FALLBACK.into());
            }
            let mut previous = CreateRectRgn(0, 0, 0, 0);
            if previous.is_invalid() {
                return Err(FALLBACK.into());
            }
            if GetWindowRgn(owner, previous).0 == 0 {
                let _ = DeleteObject(previous);
                previous = HRGN::default();
            }
            let empty = CreateRectRgn(0, 0, 0, 0);
            if empty.is_invalid() || SetWindowRgn(owner, empty, true) == 0 {
                if !empty.is_invalid() {
                    let _ = DeleteObject(empty);
                }
                if !previous.is_invalid() {
                    let _ = DeleteObject(previous);
                }
                return Err(FALLBACK.into());
            }
            Ok(Self { owner, previous })
        }
    }
}
impl Drop for PickerMask {
    fn drop(&mut self) {
        unsafe {
            let valid = Self::owns_window(self.owner);
            if !valid || SetWindowRgn(self.owner, self.previous, true) == 0 {
                if !self.previous.is_invalid() {
                    let _ = DeleteObject(self.previous);
                }
                if !valid {
                    return;
                }
                let _ = SetWindowRgn(self.owner, HRGN::default(), true);
            }
            if IsIconic(self.owner).as_bool() {
                let _ = ShowWindowAsync(self.owner, SW_RESTORE);
            }
        }
    }
}

fn hover(point: POINT, prior: Option<&Candidate>) -> Result<Option<(Candidate, RECT)>, String> {
    let hwnd = unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) };
    let Some((pid, thread)) = eligible(hwnd, false) else {
        return Ok(None);
    };
    let mut rect = RECT::default();
    unsafe {
        GetWindowRect(hwnd, &mut rect).map_err(|_| FALLBACK)?;
    }
    let handle = hwnd.0 as isize;
    let row = if let Some(candidate) =
        prior.filter(|a| a.hwnd == handle && a.pid == pid && a.thread == thread)
    {
        candidate.clone()
    } else {
        Candidate {
            id: inventory::token()?,
            hwnd: handle,
            pid,
            thread,
            image: process_image(pid),
        }
    };
    Ok(Some((row, rect)))
}
pub(in crate::window_inspect) fn pick(
    owner: isize,
    alive: impl Fn() -> bool,
) -> Result<Candidate, String> {
    if !alive() || scan_task::cancelled() {
        return Err("scan:cancelled".into());
    }
    static MASK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _access = MASK.try_lock().map_err(|_| FALLBACK)?;
    if owner == 0 {
        return Err(FALLBACK.into());
    }
    let _restore = PickerMask::apply(HWND(owner as _))?;
    let border = Outline::new()?;
    let mut prior: Option<Candidate> = None;
    let start = Instant::now();
    let mut previous = None;
    loop {
        if !alive() || scan_task::cancelled() || unsafe { GetAsyncKeyState(VK_ESCAPE.0.into()) } < 0
        {
            return Err("scan:cancelled".into());
        }
        if start.elapsed() > Duration::from_secs(20)
            || unsafe { IsIconic(HWND(owner as _)) }.as_bool()
        {
            return Err(FALLBACK.into());
        }
        let mut point = POINT::default();
        unsafe {
            GetCursorPos(&mut point).map_err(|_| FALLBACK)?;
        }
        let held = unsafe { GetAsyncKeyState(VK_LBUTTON.0.into()) } < 0;
        let next = hover(point, prior.as_ref())?;
        if !held {
            // Never substitute a different window beneath a closing target.
            let (row, _) = next.ok_or(FALLBACK)?;
            if !prior.is_some_and(|p| p.id == row.id) {
                return Err(FALLBACK.into());
            }
            row.check()?;
            return Ok(row);
        }
        let rect = next.as_ref().map(|(_, r)| *r);
        if rect != previous {
            border.show(rect)?;
            previous = rect;
        }
        prior = next.map(|(row, _)| row);
        std::thread::sleep(Duration::from_millis(16));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picking_hides_only_the_owner_and_restores_its_region_on_cancel() {
        use windows::Win32::Graphics::Gdi::{
            CreateRectRgn, GetWindowRgnBox, SetWindowRgn, NULLREGION,
        };
        unsafe {
            let owner = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                -20000,
                -20000,
                120,
                80,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let cleanup = Outline(vec![owner]);
            let mut bounds = RECT::default();
            let original = GetWindowRgnBox(owner, &mut bounds);
            {
                let _mask = PickerMask::apply(owner).unwrap();
                assert_eq!(GetWindowRgnBox(owner, &mut bounds), NULLREGION);
            }
            assert_eq!(GetWindowRgnBox(owner, &mut bounds), original);
            let shape = CreateRectRgn(1, 2, 100, 71);
            assert_ne!(SetWindowRgn(owner, shape, false), 0);
            let mut rect = RECT::default();
            let before = GetWindowRgnBox(owner, &mut rect);
            let mut during = RECT::default();
            let checked = std::cell::Cell::new(false);
            let r = pick(owner.0 as isize, || {
                if !checked.replace(true) {
                    return true;
                }
                let mut bounds = RECT::default();
                assert_eq!(GetWindowRgnBox(owner, &mut bounds), NULLREGION);
                false
            });
            assert_eq!(r.err().as_deref(), Some("scan:cancelled"));
            assert_eq!(GetWindowRgnBox(owner, &mut during), before);
            assert_eq!(during, rect);
            drop(cleanup);
        }
    }
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetGuiResources, GetProcessHandleCount, GR_USEROBJECTS,
    };
    fn counts() -> (u32, u32) {
        unsafe {
            let process = GetCurrentProcess();
            let mut handles = 0;
            GetProcessHandleCount(process, &mut handles).unwrap();
            (handles, GetGuiResources(process, GR_USEROBJECTS))
        }
    }
    #[test]
    #[ignore = "isolated interactive Windows resource check"]
    fn cancel_and_release_one_hundred_times() {
        let cold = counts();
        let mut before = cold;
        let mut slowest = Duration::ZERO;
        for i in 0..105 {
            if i == 5 {
                before = counts();
                eprintln!("cold {cold:?}, warmed {before:?}");
            }
            if i >= 5 && (i - 5) % 10 == 0 {
                eprintln!("round {} {:?}", i - 5, counts());
            }
            let preview = Outline::new().unwrap();
            preview
                .show(Some(RECT {
                    left: -20000,
                    top: -20000,
                    right: -19800,
                    bottom: -19900,
                }))
                .unwrap();
            let handles = preview.0.clone();
            let started = Instant::now();
            drop(preview);
            assert!(handles.iter().all(|&h| !unsafe { IsWindow(h) }.as_bool()));
            let scan = scan_task::begin().unwrap();
            let result = scan_task::run_scoped(scan, "window-target", || pick(0, || false));
            assert_eq!(result.unwrap().err().as_deref(), Some("scan:cancelled"));
            assert!(scan_task::progress(scan).is_none());
            slowest = slowest.max(started.elapsed());
        }
        let after = counts();
        eprintln!("100 cancellations: (handles,user) {before:?} -> {after:?}, slowest {slowest:?}");
        assert!(after.0 <= before.0 + 2 && after.1 <= before.1);
    }
}
