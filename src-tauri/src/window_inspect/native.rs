//! A handle never leaves the native process. Read the process through one
//! limited-query handle, and reject a changed window before using its result.
pub(super) mod picker;
use crate::{fsutil, inventory, scan_task};
use std::{collections::HashMap, path::Path};
use windows::Win32::{
    Foundation::{CloseHandle, BOOL, FILETIME, HWND, LPARAM, RECT},
    Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
    System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    UI::WindowsAndMessaging::*,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Image {
    pub path: String,
    created: (u32, u32),
    pub file: (u64, [u8; 16]),
}

#[derive(Clone)]
pub(super) struct Candidate {
    pub id: String,
    hwnd: isize,
    pid: u32,
    thread: u32,
    pub image: Option<Image>,
}

fn process_image(pid: u32) -> Option<Image> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut start = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let times = GetProcessTimes(handle, &mut start, &mut exit, &mut kernel, &mut user);
        let path = crate::locks::image_path_for(handle);
        let _ = CloseHandle(handle);
        times.ok()?;
        let path = path?;
        let pins = fsutil::pin_local_scan_path(Path::new(&path)).ok()?;
        let file = fsutil::object_identity(pins.last()?).ok()?;
        Some(Image {
            path,
            file,
            created: (start.dwHighDateTime, start.dwLowDateTime),
        })
    }
}
fn eligible(hwnd: HWND, allow_self: bool) -> Option<(u32, u32)> {
    unsafe {
        let mut pid = 0;
        let thread = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if thread == 0
            || pid == 0
            || (!allow_self && pid == std::process::id())
            || !IsWindowVisible(hwnd).as_bool()
            || hwnd == GetShellWindow()
            || hwnd == GetDesktopWindow()
            || GetAncestor(hwnd, GA_ROOT) != hwnd
        {
            return None;
        }
        let mut class = [0u16; 128];
        let n = GetClassNameW(hwnd, &mut class);
        if n == 0
            || matches!(
                String::from_utf16_lossy(&class[..n as usize]).as_str(),
                "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Progman" | "WorkerW"
            )
        {
            return None;
        }
        let mut cloaked = 0u32;
        let mut rect = RECT::default();
        if DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4).is_err()
            || cloaked != 0
            || GetWindowRect(hwnd, &mut rect).is_err()
            || rect.left >= rect.right
            || rect.top >= rect.bottom
        {
            return None;
        }
        Some((pid, thread))
    }
}

impl Candidate {
    pub fn label(&self) -> String {
        self.image
            .as_ref()
            .and_then(|i| Path::new(&i.path).file_name()?.to_str())
            .unwrap_or_default()
            .to_owned()
    }
    pub fn check(&self) -> Result<&Image, String> {
        self.check_with(false)
    }
    fn check_with(&self, allow_self: bool) -> Result<&Image, String> {
        let hwnd = HWND(self.hwnd as _);
        if eligible(hwnd, allow_self) != Some((self.pid, self.thread)) {
            return Err("window:gone".into());
        }
        let original = self.image.as_ref().ok_or("window:denied")?;
        let now = process_image(self.pid).ok_or("window:denied")?;
        if &now != original || eligible(hwnd, allow_self) != Some((self.pid, self.thread)) {
            return Err("window:changed".into());
        }
        Ok(original)
    }
    pub fn title(&self) -> String {
        let hwnd = HWND(self.hwnd as _);
        if eligible(hwnd, false) != Some((self.pid, self.thread)) {
            return String::new();
        }
        let mut buf = [0u16; 128];
        let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }
}

struct Collection {
    windows: Vec<Candidate>,
    images: HashMap<u32, Option<Image>>,
    omitted: usize,
    only_process: Option<u32>,
}
impl Collection {
    fn visit(&mut self, hwnd: HWND) -> Result<(), String> {
        let Some((pid, thread)) = eligible(hwnd, self.only_process.is_some()) else {
            return Ok(());
        };
        if self.only_process.is_some_and(|p| p != pid) {
            return Ok(());
        }
        if self.windows.len() >= 256 {
            self.omitted += 1;
            return Ok(());
        }
        let image = self
            .images
            .entry(pid)
            .or_insert_with(|| process_image(pid))
            .clone();
        self.windows.push(Candidate {
            id: inventory::token()?,
            hwnd: hwnd.0 as isize,
            pid,
            thread,
            image,
        });
        Ok(())
    }
}

unsafe extern "system" fn enumerate(hwnd: HWND, data: LPARAM) -> BOOL {
    let collection = unsafe { &mut *(data.0 as *mut Collection) };
    BOOL::from(!scan_task::cancelled() && collection.visit(hwnd).is_ok())
}
pub(super) fn list(only_process: Option<u32>) -> Result<(Vec<Candidate>, usize), String> {
    let mut data = Collection {
        windows: vec![],
        images: HashMap::new(),
        omitted: 0,
        only_process,
    };
    unsafe {
        EnumWindows(
            Some(enumerate),
            LPARAM((&mut data as *mut Collection) as isize),
        )
    }
    .map_err(|_| "window:enumeration")?;
    Ok((data.windows, data.omitted))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use windows::core::w;
    use windows::Win32::Foundation::COLORREF;

    struct Fixtures(Vec<HWND>);
    impl Drop for Fixtures {
        fn drop(&mut self) {
            for hwnd in self.0.drain(..) {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
    }
    #[test]
    #[ignore = "requires an interactive desktop; transparent non-activating local windows"]
    fn controlled_window_identity_and_latency() {
        let mut fixtures = Fixtures(vec![]);
        for i in 0..50 {
            unsafe {
                let h = CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW,
                    w!("STATIC"),
                    w!("Window fixture"),
                    WS_POPUP,
                    i - 25,
                    0,
                    8,
                    8,
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap();
                fixtures.0.push(h);
                SetLayeredWindowAttributes(h, COLORREF(0), 0, LWA_ALPHA).unwrap();
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            }
        }
        let mut times = Vec::new();
        for i in 0..31 {
            let start = Instant::now();
            let (items, omitted) = list(Some(std::process::id())).unwrap();
            if i > 0 {
                times.push(start.elapsed().as_micros())
            }
            assert_eq!(omitted, 0);
            assert_eq!(
                items
                    .iter()
                    .filter(|item| fixtures.0.contains(&HWND(item.hwnd as _)))
                    .count(),
                50
            );
            assert!(items.iter().all(|c| c.check_with(true).is_ok()));
        }
        times.sort();
        let mut known = list(Some(std::process::id())).unwrap().0.remove(0);
        let original = known.clone();
        known.pid = 0;
        assert_eq!(known.check_with(true).unwrap_err(), "window:gone");
        known = original.clone();
        known.image = None;
        assert_eq!(known.check_with(true).unwrap_err(), "window:denied");
        known = original.clone();
        known.image.as_mut().unwrap().created = (0, 0);
        assert_eq!(known.check_with(true).unwrap_err(), "window:changed");
        drop(fixtures);
        assert_eq!(original.check_with(true).unwrap_err(), "window:gone");
        eprintln!(
            "50 controlled windows x30, 1500 verified; us median={} p95={} max={} monitors={}",
            times[14],
            times[28],
            times[29],
            unsafe { GetSystemMetrics(SM_CMONITORS) }
        );
    }
}
