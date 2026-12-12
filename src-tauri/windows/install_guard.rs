//! Read-only Windows Installer immediate action. No scripts or installed
//! application files are required before the installation transaction starts.
use std::path::Path;

#[link(name = "msi")]
extern "system" {
    fn MsiGetTargetPathW(session: u32, name: *const u16, out: *mut u16, len: *mut u32) -> u32;
    fn MsiGetPropertyW(session: u32, name: *const u16, out: *mut u16, len: *mut u32) -> u32;
    fn MsiSetPropertyW(session: u32, name: *const u16, value: *const u16) -> u32;
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

fn read(
    session: u32,
    name: &str,
    get: unsafe extern "system" fn(u32, *const u16, *mut u16, *mut u32) -> u32,
) -> Option<String> {
    let mut data = vec![0; 32768];
    let mut len = data.len() as u32;
    let error = unsafe { get(session, wide(name).as_ptr(), data.as_mut_ptr(), &mut len) };
    if error != 0 {
        return None;
    }
    String::from_utf16(data.get(..len as usize)?).ok()
}

fn normalized(path: &str) -> String {
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn separate_directory(session: u32) -> Option<bool> {
    let target = read(session, "INSTALLDIR", MsiGetTargetPathW)?;
    let user = read(session, "REMOVA_USER_DIR", MsiGetPropertyW)?;
    let dir = Path::new(&target);
    if !dir.is_absolute() || normalized(&target) == normalized(&user) {
        return Some(false);
    }
    // Only probe the resolved MSI target. Never open a path supplied by HKCU.
    // The marker also covers aliases and installations owned by other users.
    dir.join(".remova-install-channel")
        .try_exists()
        .ok()
        .map(|present| !present)
}

#[no_mangle]
pub extern "system" fn CheckInstallDirectory(session: u32) -> u32 {
    let conflict = if separate_directory(session) == Some(true) {
        ""
    } else {
        "1"
    };
    unsafe {
        MsiSetPropertyW(
            session,
            wide("RemovaDirConflict").as_ptr(),
            wide(conflict).as_ptr(),
        )
    }
}
