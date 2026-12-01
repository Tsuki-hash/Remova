use std::fs::File;
use std::io;
use std::os::windows::io::AsRawHandle;
use windows::Win32::Foundation::{LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
use windows::Win32::Security::{
    AclSizeInformation, EqualSid, GetAclInformation, GetLengthSid, GetSecurityDescriptorControl,
    ACL, ACL_SIZE_INFORMATION, DACL_SECURITY_INFORMATION, LABEL_SECURITY_INFORMATION,
    OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_DACL_AUTO_INHERITED,
    SE_DACL_AUTO_INHERIT_REQ, SE_DACL_PRESENT, SE_DACL_PROTECTED,
};

struct DirectorySecurity {
    descriptor: PSECURITY_DESCRIPTOR,
    owner: PSID,
    dacl: *mut ACL,
    label: *mut ACL,
}

impl Drop for DirectorySecurity {
    fn drop(&mut self) {
        unsafe {
            let _ = LocalFree(HLOCAL(self.descriptor.0));
        }
    }
}

impl DirectorySecurity {
    fn read(file: &File, include_label: bool) -> io::Result<Self> {
        let mut result = Self {
            descriptor: PSECURITY_DESCRIPTOR::default(),
            owner: PSID::default(),
            dacl: std::ptr::null_mut(),
            label: std::ptr::null_mut(),
        };
        let label = if include_label {
            LABEL_SECURITY_INFORMATION
        } else {
            windows::Win32::Security::OBJECT_SECURITY_INFORMATION(0)
        };
        unsafe {
            GetSecurityInfo(
                HANDLE(file.as_raw_handle()),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION | label,
                Some(&mut result.owner),
                None,
                Some(&mut result.dacl),
                include_label.then_some(&mut result.label),
                Some(&mut result.descriptor),
            )
        }
        .ok()
        .map_err(io::Error::other)?;
        Ok(result)
    }

    fn inheritance(&self) -> io::Result<u16> {
        let mut control = 0;
        let mut revision = 0;
        unsafe { GetSecurityDescriptorControl(self.descriptor, &mut control, &mut revision) }
            .map_err(io::Error::other)?;
        let mask =
            SE_DACL_PRESENT | SE_DACL_PROTECTED | SE_DACL_AUTO_INHERITED | SE_DACL_AUTO_INHERIT_REQ;
        Ok(control & mask.0)
    }

    fn aces(&self, acl: *mut ACL) -> io::Result<Option<(u8, &[u8])>> {
        if acl.is_null() {
            return Ok(None);
        }
        let mut info = ACL_SIZE_INFORMATION::default();
        unsafe {
            GetAclInformation(
                acl,
                (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
                std::mem::size_of_val(&info) as u32,
                AclSizeInformation,
            )
        }
        .map_err(io::Error::other)?;
        let header_size = std::mem::size_of::<ACL>();
        let ace_bytes = (info.AclBytesInUse as usize)
            .checked_sub(header_size)
            .ok_or_else(|| io::Error::other("invalid directory DACL"))?;
        // The returned ACL lives inside this descriptor. Ignore unused
        // allocation bytes, keeping ACE order and inherited flags intact.
        unsafe {
            let start = acl.cast::<u8>().add(header_size);
            Ok(Some((
                (*acl).AclRevision,
                std::slice::from_raw_parts(start, ace_bytes),
            )))
        }
    }
}

pub(super) fn directories_equal(source: &File, target: &File) -> io::Result<bool> {
    let source = DirectorySecurity::read(source, false)?;
    let target = DirectorySecurity::read(target, false)?;
    Ok(unsafe { EqualSid(source.owner, target.owner) }.is_ok()
        && source.inheritance()? == target.inheritance()?
        && source.aces(source.dacl)? == target.aces(target.dacl)?)
}

type StoredAcl = Option<(u8, Vec<u8>)>;
pub(crate) type ObjectSecurity = (u16, Vec<u8>, StoredAcl, StoredAcl);

pub(crate) fn object_security(file: &File) -> io::Result<ObjectSecurity> {
    let security = DirectorySecurity::read(file, true)?;
    if security.owner.0.is_null() {
        return Err(io::Error::other("file owner is unavailable"));
    }
    let owner = unsafe {
        std::slice::from_raw_parts(
            security.owner.0.cast(),
            GetLengthSid(security.owner) as usize,
        )
    };
    Ok((
        security.inheritance()?,
        owner.to_vec(),
        security
            .aces(security.dacl)?
            .map(|(rev, aces)| (rev, aces.to_vec())),
        security
            .aces(security.label)?
            .map(|(rev, aces)| (rev, aces.to_vec())),
    ))
}
