#[cfg(windows)]
pub fn install() {
    use std::path::Path;
    use windows::{
        Win32::{
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize, IPersistFile,
            },
            UI::Shell::{
                FOLDERID_Desktop, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink,
            },
        },
        core::{GUID, Interface, PCWSTR},
    };

    unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
            return;
        }
        let Ok(link): Result<IShellLinkW, _> =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
        else {
            return;
        };
        let exe = std::env::current_exe().unwrap_or_default();
        let exe = windows::core::HSTRING::from(exe.as_os_str());
        let icon_path = crate::paths::icon();
        let icon = windows::core::HSTRING::from(icon_path.as_os_str());
        let work = std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        let work = windows::core::HSTRING::from(work.as_os_str());
        if link.SetPath(PCWSTR(exe.as_ptr())).is_err()
            || link.SetWorkingDirectory(PCWSTR(work.as_ptr())).is_err()
            || link.SetIconLocation(PCWSTR(icon.as_ptr()), 0).is_err()
        {
            return;
        }
        let Ok(persist) = link.cast::<IPersistFile>() else {
            return;
        };
        let Ok(desktop) =
            SHGetKnownFolderPath(&FOLDERID_Desktop as *const GUID, KF_FLAG_DEFAULT, None)
        else {
            return;
        };
        let target = windows::core::HSTRING::from(format!(
            "{}\\JiuDown.lnk",
            desktop.to_string().unwrap_or_default()
        ));
        let _ = persist.Save(PCWSTR(target.as_ptr()), true);
        CoUninitialize();
    }
}

#[cfg(not(windows))]
pub fn install() {}
