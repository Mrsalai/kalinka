//! Refuse gameplay when the title's volume cannot be verified as NVMe.
//!
//! Resolve the executable first so directory junctions and volume mount points
//! are checked at their destination. Query every physical extent: a spanned
//! volume is accepted only when every backing disk reports the NVMe bus.

use std::ffi::OsStr;
use std::mem::{offset_of, size_of};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};

use anyhow::{Context, Result, bail, ensure};
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::Storage::FileSystem::{
    BusTypeNvme, CreateFileW, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetVolumeNameForVolumeMountPointW, GetVolumePathNameW, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
    OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::{
    DISK_EXTENT, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR,
    STORAGE_PROPERTY_QUERY, StorageDeviceProperty, VOLUME_DISK_EXTENTS,
};

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(Some(0)).collect()
}

fn device(path: &OsStr) -> Result<OwnedHandle> {
    let path = wide(path);
    // SAFETY: the path is nul-terminated; zero access only queries properties.
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error()).context("opening the storage device");
    }
    // SAFETY: CreateFileW returned an owned, valid handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn volume_for(path: &Path) -> Result<OwnedHandle> {
    let resolved = std::fs::canonicalize(path).context("resolving the game executable")?;
    let path = wide(resolved.as_os_str());
    let mut mount = vec![0u16; 32768];
    // SAFETY: input is nul-terminated and the output buffer has the stated length.
    ensure!(
        unsafe { GetVolumePathNameW(path.as_ptr(), mount.as_mut_ptr(), mount.len() as u32) } != 0,
        "finding the game volume: {}",
        std::io::Error::last_os_error()
    );
    let mut name = vec![0u16; 32768];
    // SAFETY: GetVolumePathNameW returned a nul-terminated mount point.
    ensure!(
        unsafe {
            GetVolumeNameForVolumeMountPointW(mount.as_ptr(), name.as_mut_ptr(), name.len() as u32)
        } != 0,
        "resolving the game volume: {}",
        std::io::Error::last_os_error()
    );
    let end = name
        .iter()
        .position(|&c| c == 0)
        .context("invalid volume name")?;
    ensure!(
        end > 0 && name[end - 1] == b'\\' as u16,
        "invalid volume name"
    );
    // CreateFile opens the volume GUID without its trailing backslash.
    use std::os::windows::ffi::OsStringExt;
    let name = std::ffi::OsString::from_wide(&name[..end - 1]);
    device(&name)
}

fn extents(volume: &OwnedHandle) -> Result<Vec<u32>> {
    // u64 backing provides DISK_EXTENT alignment; the generous bounded buffer
    // also handles volumes with more than one extent without guessing a count.
    let mut buffer = vec![0u64; 8192];
    let mut returned = 0u32;
    // SAFETY: the buffer is writable for the specified byte length.
    let ok = unsafe {
        DeviceIoControl(
            volume.as_raw_handle(),
            IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
            null(),
            0,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * 8) as u32,
            &mut returned,
            null_mut(),
        )
    };
    ensure!(
        ok != 0,
        "querying the game volume's disks: {}",
        std::io::Error::last_os_error()
    );
    let offset = offset_of!(VOLUME_DISK_EXTENTS, Extents);
    ensure!(
        returned as usize >= offset,
        "incomplete volume extent information"
    );
    let count = buffer[0] as u32 as usize;
    ensure!(
        count > 0 && count <= (returned as usize - offset) / size_of::<DISK_EXTENT>(),
        "invalid volume extent information"
    );
    // SAFETY: the header and all requested extents fit in the returned buffer.
    let items = unsafe {
        std::slice::from_raw_parts(
            buffer
                .as_ptr()
                .cast::<u8>()
                .add(offset)
                .cast::<DISK_EXTENT>(),
            count,
        )
    };
    Ok(items.iter().map(|e| e.DiskNumber).collect())
}

fn bus_type(disk: u32) -> Result<i32> {
    let disk_name = format!(r"\\.\PhysicalDrive{disk}");
    let disk = device(OsStr::new(&disk_name)).with_context(|| format!("opening {disk_name}"))?;
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceProperty,
        QueryType: PropertyStandardQuery,
        ..Default::default()
    };
    let mut descriptor = STORAGE_DEVICE_DESCRIPTOR::default();
    let mut returned = 0u32;
    // SAFETY: the query and descriptor have the declared sizes and live through the call.
    let ok = unsafe {
        DeviceIoControl(
            disk.as_raw_handle(),
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&raw const query).cast(),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            (&raw mut descriptor).cast(),
            size_of::<STORAGE_DEVICE_DESCRIPTOR>() as u32,
            &mut returned,
            null_mut(),
        )
    };
    ensure!(
        ok != 0,
        "querying {disk_name}: {}",
        std::io::Error::last_os_error()
    );
    ensure!(
        returned as usize >= offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType) + size_of::<i32>(),
        "incomplete storage descriptor for {disk_name}"
    );
    Ok(descriptor.BusType)
}

fn require_buses(buses: &[i32]) -> Result<()> {
    ensure!(
        !buses.is_empty(),
        "the game volume has no reported backing disks"
    );
    if buses.iter().any(|&bus| bus != BusTypeNvme) {
        bail!("the game volume is not backed entirely by NVMe storage");
    }
    Ok(())
}

pub(crate) fn require_nvme(exe: &Path) -> Result<()> {
    let check = || -> Result<()> {
        let disks = extents(&volume_for(exe)?)?;
        let buses = disks
            .into_iter()
            .map(bus_type)
            .collect::<Result<Vec<_>>>()?;
        require_buses(&buses)
    };
    check().with_context(|| {
        format!(
            "Cannot start: the drive containing {} must be a verifiable NVMe SSD",
            exe.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_nonempty_all_nvme_extents() {
        assert!(require_buses(&[BusTypeNvme]).is_ok());
        assert!(require_buses(&[BusTypeNvme, BusTypeNvme]).is_ok());
        assert!(require_buses(&[]).is_err());
        assert!(require_buses(&[BusTypeNvme, 11]).is_err());
        assert!(require_buses(&[0]).is_err());
    }

    #[test]
    fn reports_missing_executable() {
        assert!(
            require_nvme(Path::new(
                r"C:\this-vodka-test-executable-does-not-exist.exe"
            ))
            .is_err()
        );
    }

    #[test]
    #[ignore = "requires VODKA_TEST_NVME_PATH and VODKA_TEST_NON_NVME_PATH on known drives"]
    fn detects_real_volumes() {
        let nvme = std::env::var_os("VODKA_TEST_NVME_PATH").expect("NVMe test path");
        let other = std::env::var_os("VODKA_TEST_NON_NVME_PATH").expect("non-NVMe test path");
        require_nvme(Path::new(&nvme)).expect("known NVMe volume must pass");
        assert!(
            require_nvme(Path::new(&other)).is_err(),
            "known non-NVMe volume must fail"
        );
    }
}
