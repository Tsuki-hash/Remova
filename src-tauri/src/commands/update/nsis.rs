use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

pub(super) const INSTALL_CHANNEL: &str = "nsis-current-user-v1";

/// Classifies the installed layout. The updater authenticates downloads separately.
pub(crate) fn is_nsis_install(dir: &Path) -> bool {
    let uninstaller = dir.join("uninstall.exe");
    uninstaller.is_file()
        && File::open(uninstaller).is_ok_and(|mut file| check_uninstaller(&mut file).is_some())
        && File::open(dir.join(".remova-install-channel")).is_ok_and(|mut marker| {
            let mut bytes = [0; INSTALL_CHANNEL.len()];
            marker.read_exact(&mut bytes).is_ok()
                && bytes == INSTALL_CHANNEL.as_bytes()
                && matches!(marker.read(&mut [0]), Ok(0))
        })
}

fn read_at<const N: usize>(file: &mut File, offset: u64) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn check_uninstaller(file: &mut File) -> Option<()> {
    const COFF_HEADER_WITH_SIGNATURE: u64 = 24;
    const SECTION_SIZE: u64 = 40;
    const FIRSTHEADER_SIZE: usize = 28;
    const NSIS_ALIGNMENT: u64 = 512;

    let file_len = file.metadata().ok()?.len();
    let dos = read_at::<64>(file, 0).ok()?;
    let pe_offset = u64::from(u32::from_le_bytes(dos[60..64].try_into().unwrap()));
    if &dos[..2] != b"MZ" || pe_offset < dos.len() as u64 {
        return None;
    }

    let pe = read_at::<24>(file, pe_offset).ok()?;
    let sections = u64::from(u16::from_le_bytes(pe[6..8].try_into().unwrap()));
    let optional_size = u64::from(u16::from_le_bytes(pe[20..22].try_into().unwrap()));
    let characteristics = u16::from_le_bytes(pe[22..24].try_into().unwrap());
    // Windows executable image, excluding DLLs. The PE loader limits sections to 96.
    if &pe[..4] != b"PE\0\0"
        || characteristics & 0x2002 != 0x0002
        || !(1..=96).contains(&sections)
        || optional_size < 64
    {
        return None;
    }

    let optional_offset = pe_offset + COFF_HEADER_WITH_SIGNATURE;
    let optional = read_at::<64>(file, optional_offset).ok()?;
    let min_optional_size = match u16::from_le_bytes(optional[..2].try_into().unwrap()) {
        0x10b => 96,  // PE32
        0x20b => 112, // PE32+
        _ => return None,
    };
    let headers_size = u64::from(u32::from_le_bytes(optional[60..64].try_into().unwrap()));
    let section_table = optional_offset + optional_size;
    if optional_size < min_optional_size || section_table + sections * SECTION_SIZE > headers_size {
        return None;
    }

    // The NSIS stub appends its firstheader after the PE sections, at a 512-byte
    // boundary. Jump to the overlay instead of scanning the executable body.
    let mut stub_end = headers_size;
    for section in 0..sections {
        let raw = read_at::<8>(file, section_table + section * SECTION_SIZE + 16).ok()?;
        let size = u64::from(u32::from_le_bytes(raw[..4].try_into().unwrap()));
        let offset = u64::from(u32::from_le_bytes(raw[4..].try_into().unwrap()));
        if size != 0 {
            if offset < headers_size {
                return None;
            }
            stub_end = stub_end.max(offset + size);
        }
    }
    let firstheader_offset = stub_end.next_multiple_of(NSIS_ALIGNMENT);
    let available = file_len.checked_sub(firstheader_offset)?;
    let firstheader = read_at::<FIRSTHEADER_SIZE>(file, firstheader_offset).ok()?;
    let flags = u32::from_le_bytes(firstheader[..4].try_into().unwrap());
    let signature = u32::from_le_bytes(firstheader[4..8].try_into().unwrap());
    let header_size = i32::from_le_bytes(firstheader[20..24].try_into().unwrap());
    let data_size =
        u64::try_from(i32::from_le_bytes(firstheader[24..].try_into().unwrap())).ok()?;
    // NSIS allows trailing data after the payload, including a signing certificate.
    // The overlay's header length describes decompressed bytes.
    (flags & !0x0f == 0
        && flags & 1 == 1
        && signature == 0xdeadbeef
        && &firstheader[8..20] == b"NullsoftInst"
        && header_size > 0
        && data_size > FIRSTHEADER_SIZE as u64
        && data_size <= available)
        .then_some(())
}
