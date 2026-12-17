// Labels only. Tauri still supplies the monitor geometry used for selection.
// A null value denotes an unnamed built-in panel, translated by the UI.
type Names = std::collections::BTreeMap<String, Option<String>>;

#[cfg(not(windows))]
pub fn active() -> Names {
    Names::new()
}

#[cfg(windows)]
pub fn active() -> Names {
    use windows::Win32::Devices::Display::*;
    use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};

    fn read_text(units: &[u16]) -> String {
        let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
        String::from_utf16_lossy(&units[..end]).trim().to_owned()
    }

    let mut names = Names::new();
    // A hotplug between sizing and reading can invalidate the counts.
    for _ in 0..3 {
        let (mut n, mut m) = (0, 0);
        // SAFETY: both counts are writable for the duration of the call.
        let status = unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut n, &mut m) };
        if status != ERROR_SUCCESS || n == 0 || m == 0 {
            break;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); n as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); m as usize];
        // SAFETY: the two buffers have the requested number of elements.
        let status = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS, &mut n, paths.as_mut_ptr(),
                &mut m, modes.as_mut_ptr(), None,
            )
        };
        if status == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if status != ERROR_SUCCESS {
            break;
        }
        for path in paths.iter().take(n as usize) {
            let src = &path.sourceInfo;
            let dst = &path.targetInfo;
            // A cloned source may drive several physical panels.
            if paths.iter().take(n as usize).filter(|p| {
                p.sourceInfo.adapterId == src.adapterId && p.sourceInfo.id == src.id
            }).count() != 1 {
                continue;
            }
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            source.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            source.header.adapterId = src.adapterId;
            source.header.id = src.id;
            let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            target.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            target.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            target.header.adapterId = dst.adapterId;
            target.header.id = dst.id;
            // SAFETY: each packet starts with its header and has the indicated type and size.
            let ok = unsafe {
                DisplayConfigGetDeviceInfo((&raw mut source).cast()) == 0
                    && DisplayConfigGetDeviceInfo((&raw mut target).cast()) == 0
            };
            if !ok {
                continue;
            }
            let key = read_text(&source.viewGdiDeviceName).to_ascii_uppercase();
            if key.is_empty() {
                continue;
            }
            let label = read_text(&target.monitorFriendlyDeviceName);
            if !label.is_empty() {
                names.insert(key, Some(label));
            } else if matches!(dst.outputTechnology,
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED
            ) {
                names.insert(key, None);
            }
        }
        break;
    }
    names
}
