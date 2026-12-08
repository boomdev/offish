//! Windows shell integration: the common file dialog, the clipboard, and
//! tab cycling keys that WebView2 would otherwise use for focus.

use std::path::{Path, PathBuf};
use tauri::{Emitter, WebviewWindow};
use webview2_com::{
    AcceleratorKeyPressedEventHandler,
    Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_KEY_EVENT_KIND, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
    },
};
use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
        UI::Shell::{
            Common::COMDLG_FILTERSPEC, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST,
            FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS,
            FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName,
            SIGDN_FILESYSPATH,
        },
    },
    core::{HSTRING, PCWSTR},
};
use windows_sys::Win32::{
    Foundation::GlobalFree,
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
            OpenClipboard, SetClipboardData,
        },
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
        Ole::CF_UNICODETEXT,
    },
    UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT, VK_TAB},
};

/// Show the common open dialog. `None` means the user cancelled.
pub fn pick(
    owner: Option<HWND>,
    title: &str,
    folder: bool,
    multiple: bool,
    initial: Option<&Path>,
    filter: Option<(&str, &str)>,
) -> Result<Option<Vec<PathBuf>>, String> {
    let failed =
        |error: windows::core::Error| format!("The file chooser failed: {}", error.message());
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).map_err(failed)?;
        let mut options = dialog.GetOptions().map_err(failed)?
            | FOS_FORCEFILESYSTEM
            | FOS_PATHMUSTEXIST
            | FOS_NOCHANGEDIR;
        options |= if folder {
            FOS_PICKFOLDERS
        } else {
            FOS_FILEMUSTEXIST
        };
        if multiple {
            options |= FOS_ALLOWMULTISELECT;
        }
        dialog.SetOptions(options).map_err(failed)?;
        dialog.SetTitle(&HSTRING::from(title)).map_err(failed)?;
        dialog
            .SetOkButtonLabel(&HSTRING::from("Open"))
            .map_err(failed)?;
        if let Some((name, pattern)) = filter {
            let name = HSTRING::from(name);
            let pattern = HSTRING::from(pattern);
            let types = [COMDLG_FILTERSPEC {
                pszName: PCWSTR(name.as_ptr()),
                pszSpec: PCWSTR(pattern.as_ptr()),
            }];
            dialog.SetFileTypes(&types).map_err(failed)?;
        }
        if let Some(initial) = initial {
            let item: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(initial.as_os_str()), None)
                    .map_err(failed)?;
            dialog.SetFolder(&item).map_err(failed)?;
        }
        if let Err(error) = dialog.Show(owner) {
            if error.code() == ERROR_CANCELLED.to_hresult() {
                return Ok(None);
            }
            return Err(failed(error));
        }
        let items = dialog.GetResults().map_err(failed)?;
        let mut paths = Vec::new();
        for index in 0..items.GetCount().map_err(failed)? {
            let name = items
                .GetItemAt(index)
                .and_then(|item| item.GetDisplayName(SIGDN_FILESYSPATH))
                .map_err(failed)?;
            let path = name.to_hstring();
            CoTaskMemFree(Some(name.0 as *const _));
            paths.push(PathBuf::from(path.to_os_string()));
        }
        if paths.is_empty() {
            return Err("Choose a local file or folder.".into());
        }
        Ok(Some(paths))
    }
}

struct Clipboard;

impl Clipboard {
    fn open(owner: HWND) -> Result<Self, String> {
        for _ in 0..10 {
            if unsafe { OpenClipboard(owner.0) } != 0 {
                return Ok(Self);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Err("Clipboard is unavailable.".into())
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

pub fn set_clipboard(owner: HWND, text: &str) -> Result<(), String> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let _clipboard = Clipboard::open(owner)?;
    unsafe {
        if EmptyClipboard() == 0 {
            return Err("Clipboard is unavailable.".into());
        }
        let memory = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
        if memory.is_null() {
            return Err("Clipboard is unavailable.".into());
        }
        let target = GlobalLock(memory) as *mut u16;
        if target.is_null() {
            GlobalFree(memory);
            return Err("Clipboard is unavailable.".into());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), target, wide.len());
        GlobalUnlock(memory);
        // The clipboard owns the memory once SetClipboardData succeeds.
        if SetClipboardData(CF_UNICODETEXT.into(), memory).is_null() {
            GlobalFree(memory);
            return Err("Clipboard is unavailable.".into());
        }
    }
    Ok(())
}

pub fn clipboard_text(owner: HWND) -> Result<Option<String>, String> {
    if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT.into()) } == 0 {
        return Ok(None);
    }
    let _clipboard = Clipboard::open(owner)?;
    unsafe {
        let memory = GetClipboardData(CF_UNICODETEXT.into());
        if memory.is_null() {
            return Ok(None);
        }
        let source = GlobalLock(memory) as *const u16;
        if source.is_null() {
            return Ok(None);
        }
        let units = std::slice::from_raw_parts(source, GlobalSize(memory) / 2);
        let end = units
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(units.len());
        let text = String::from_utf16_lossy(&units[..end]);
        GlobalUnlock(memory);
        Ok(Some(text))
    }
}

/// `Some(backward)` for Ctrl+Tab and Ctrl+Shift+Tab.
fn tab_cycle_direction(key: u32, control: bool, shift: bool, alt: bool) -> Option<bool> {
    (key == u32::from(VK_TAB) && control && !alt).then_some(shift)
}

pub fn register_tab_shortcuts(window: WebviewWindow) -> tauri::Result<()> {
    let target = window.clone();
    window.with_webview(move |webview| {
        let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
            let mut key = 0;
            unsafe {
                args.KeyEventKind(&mut kind)?;
                args.VirtualKey(&mut key)?;
            }
            if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN {
                return Ok(());
            }
            let held = |key| unsafe { GetKeyState(i32::from(key)) } < 0;
            let Some(backward) =
                tab_cycle_direction(key, held(VK_CONTROL), held(VK_SHIFT), held(VK_MENU))
            else {
                return Ok(());
            };
            // Consume the shortcut before WebView2 can use it to move focus.
            unsafe { args.SetHandled(true)? };
            let _ = target.emit_to(target.label(), "offish-cycle-tab", backward);
            Ok(())
        }));
        let mut token = 0;
        let _ = unsafe {
            webview
                .controller()
                .add_AcceleratorKeyPressed(&handler, &mut token)
        };
    })
}

#[cfg(test)]
mod tests {
    use super::tab_cycle_direction;

    const TAB: u32 = 0x09;

    #[test]
    fn control_tab_cycles_forward_and_shifted_backward() {
        assert_eq!(tab_cycle_direction(TAB, true, false, false), Some(false));
        assert_eq!(tab_cycle_direction(TAB, true, true, false), Some(true));
    }

    #[test]
    fn ordinary_focus_and_other_shortcuts_pass_through() {
        assert_eq!(tab_cycle_direction(TAB, false, false, false), None);
        assert_eq!(tab_cycle_direction(TAB, false, true, false), None);
        assert_eq!(tab_cycle_direction(TAB, false, false, true), None);
        assert_eq!(tab_cycle_direction(TAB, true, false, true), None);
        assert_eq!(
            tab_cycle_direction(u32::from(b'W'), true, false, false),
            None
        );
    }
}
