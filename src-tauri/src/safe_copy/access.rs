//! Read the security descriptor of the exact open object. No ACLs are changed.
use super::{Error, PRIVATE};
use std::{collections::BTreeSet, os::windows::io::AsRawHandle};
use windows::Win32::{
    Foundation::{LocalFree, HANDLE, HLOCAL},
    Security::{
        Authorization::{GetSecurityInfo, SE_FILE_OBJECT},
        GetAce, ACCESS_ALLOWED_ACE, ACE_HEADER, DACL_SECURITY_INFORMATION, INHERIT_ONLY_ACE,
        OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    },
};

struct Descriptor(PSECURITY_DESCRIPTOR);
impl Drop for Descriptor {
    fn drop(&mut self) {
        unsafe {
            let _ = LocalFree(HLOCAL(self.0 .0));
        }
    }
}

pub(super) fn readers(
    file: &impl AsRawHandle,
    user: &str,
    private: bool,
) -> Result<BTreeSet<String>, Error> {
    let mut grants = BTreeSet::new();
    unsafe {
        let mut acl = std::ptr::null_mut();
        let mut owner = PSID::default();
        let mut sd = Descriptor(PSECURITY_DESCRIPTOR::default());
        GetSecurityInfo(
            HANDLE(file.as_raw_handle()),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            Some(&mut acl),
            None,
            Some(&mut sd.0),
        )
        .ok()
        .map_err(|_| PRIVATE)?;
        if owner.0.is_null() || acl.is_null() {
            return Err(PRIVATE.into());
        }
        let trusted = |s: &str| s == user || matches!(s, "S-1-5-18" | "S-1-5-32-544");
        if private && !trusted(&crate::sysops::sid_to_string(owner).ok_or(PRIVATE)?) {
            return Err(PRIVATE.into());
        }
        for i in 0..(*acl).AceCount {
            let mut raw = std::ptr::null_mut();
            GetAce(acl, i.into(), &mut raw).map_err(|_| PRIVATE)?;
            let header = &*raw.cast::<ACE_HEADER>();
            if header.AceFlags & INHERIT_ONLY_ACE.0 as u8 != 0 {
                continue;
            }
            // Complex grants and deny combinations cannot prove a subset.
            if header.AceType != 0 {
                return Err(PRIVATE.into());
            }
            let allow = &*raw.cast::<ACCESS_ALLOWED_ACE>();
            let sid = crate::sysops::sid_to_string(PSID(
                std::ptr::addr_of!(allow.SidStart).cast_mut().cast(),
            ))
            .ok_or(PRIVATE)?;
            if private && !trusted(&sid) {
                return Err(PRIVATE.into());
            }
            // FILE_READ_DATA, GENERIC_READ or GENERIC_ALL.
            if allow.Mask & 0x9000_0001 != 0 {
                grants.insert(sid);
            }
        }
    }
    if private && !grants.contains(user) {
        return Err(PRIVATE.into());
    }
    // The source was opened for read with this process token.
    if !private {
        grants.insert(user.into());
    }
    Ok(grants)
}
