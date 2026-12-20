//! Installed apps, as Windows lists them in its "Applications" shell folder
//! (`shell:AppsFolder`): desktop programs from the Start menu and packaged
//! (Store/MSIX) apps alike. This is the list the Start menu's "All apps"
//! shows, so it is what a launcher should offer.

use std::io;

use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, KF_FLAG_DEFAULT,
    SHGetKnownFolderItem, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};
use windows::core::PWSTR;

/// One entry of the Applications folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    /// The name the Start menu shows ("Calculator").
    pub name: String,
    /// The folder's parsing name: an AppUserModelID for packaged apps
    /// (`Microsoft.WindowsCalculator_8wekyb3d8bbwe!App`), a path or ID for
    /// desktop programs. Opening `shell:AppsFolder\<id>` launches the app.
    pub id: String,
}

/// Lists the Applications folder. Runs on its own thread, so the calling
/// thread's COM state is never touched.
pub fn list() -> io::Result<Vec<AppEntry>> {
    std::thread::spawn(list_on_this_thread)
        .join()
        .map_err(|_| io::Error::other("the app enumeration thread panicked"))?
}

fn list_on_this_thread() -> io::Result<Vec<AppEntry>> {
    // SAFETY: called once on a fresh thread this module owns; the matching
    // CoUninitialize runs on the same thread after every COM object below
    // has been dropped (they live in `enumerate`'s scope).
    let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    if init.is_err() {
        return Err(io::Error::other(format!("CoInitializeEx: {init:?}")));
    }
    let result = enumerate();
    // SAFETY: balances the successful CoInitializeEx above, on its thread.
    unsafe { CoUninitialize() };
    result
}

fn enumerate() -> io::Result<Vec<AppEntry>> {
    // SAFETY: FOLDERID_AppsFolder is a valid known-folder GUID that outlives
    // the call; a null token means the current user.
    let folder: IShellItem =
        unsafe { SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) }
            .map_err(|e| io::Error::other(format!("SHGetKnownFolderItem(AppsFolder): {e}")))?;
    // SAFETY: `folder` is a live IShellItem; BHID_EnumItems is a valid
    // handler GUID; no bind context is needed.
    let items: IEnumShellItems = unsafe { folder.BindToHandler(None, &BHID_EnumItems) }
        .map_err(|e| io::Error::other(format!("BindToHandler(EnumItems): {e}")))?;

    let mut apps = Vec::new();
    loop {
        let mut batch: [Option<IShellItem>; 1] = [None];
        let mut fetched = 0u32;
        // SAFETY: `batch` has room for exactly the one item requested and
        // `fetched` is a valid out-pointer for the call's duration.
        let hr = unsafe { items.Next(&mut batch, Some(&mut fetched)) };
        if hr.is_err() {
            return Err(io::Error::other(format!("IEnumShellItems::Next: {hr:?}")));
        }
        if fetched == 0 {
            break;
        }
        let Some(item) = batch[0].take() else { break };
        let (Some(name), Some(id)) = (
            display_name(&item, SIGDN_NORMALDISPLAY),
            display_name(&item, SIGDN_PARENTRELATIVEPARSING),
        ) else {
            continue;
        };
        if !name.is_empty() && !id.is_empty() {
            apps.push(AppEntry { name, id });
        }
    }
    Ok(apps)
}

/// One of an item's names, or `None` if the shell cannot give it.
fn display_name(item: &IShellItem, kind: SIGDN) -> Option<String> {
    // SAFETY: `item` is a live IShellItem. On success the shell allocates
    // the string with CoTaskMemAlloc; it is copied, then freed exactly once.
    unsafe {
        let raw: PWSTR = item.GetDisplayName(kind).ok()?;
        let text = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const _));
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every interactive Windows session lists some apps (File Explorer,
    /// Settings, ...). Run with `cargo test -p is-winfs -- --ignored`.
    #[test]
    #[ignore]
    fn lists_this_users_apps() {
        let apps = list().unwrap();
        assert!(!apps.is_empty());
        for a in &apps {
            assert!(!a.name.is_empty() && !a.id.is_empty(), "{a:?}");
        }
        eprintln!("{} apps, e.g. {:?}", apps.len(), &apps[..apps.len().min(5)]);
    }

    #[test]
    fn listing_does_not_fail() {
        list().unwrap();
    }
}
