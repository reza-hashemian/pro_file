//! "Show in folder" on Windows.
//!
//! Browsers and chats call `SHOpenFolderAndSelectItems`. Windows then starts the
//! program for folders with nothing but the folder, waits until a window for that
//! folder is in the list of shell windows, and tells that window what to select.
//! So this program puts itself in the list for a while and listens.

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    E_NOTIMPL, E_POINTER, HWND, LPARAM, RECT, SHANDLE_PTR, VARIANT_BOOL,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, DISPATCH_FLAGS, DISPPARAMS, EXCEPINFO, IDispatch, IDispatch_Impl,
    IServiceProvider, IServiceProvider_Impl, ITypeInfo,
};
use windows::Win32::System::Ole::IOleWindow_Impl;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::System::Variant::{InitVariantFromBuffer, VARIANT};
use windows::Win32::UI::Controls::LPFNSVADDPROPSHEETPAGE;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    _SVGIO, FOLDERSETTINGS, ILCombine, ILCreateFromPathW, ILFree, ILGetSize, ILRemoveLastID,
    IShellBrowser, IShellView, IShellView_Impl, IShellWindows, IWebBrowser_Impl, IWebBrowserApp,
    IWebBrowserApp_Impl, SHGetDesktopFolder, SHGetNameFromIDList, SHParseDisplayName,
    SIGDN_FILESYSPATH, SVSI_DESELECTOTHERS, SVSI_SELECT, SWC_BROWSER, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, MSG, SetTimer, WINDOW_EX_STYLE,
    WS_POPUP,
};
use windows::core::{BOOL, BSTR, GUID, HRESULT, HSTRING, IUnknownImpl, Ref, Result, implement, w};

/// How long the program stays in the list. The call comes right after the start;
/// a second one for the same folder may follow.
const STAY: Duration = Duration::from_secs(12);
/// Several files are named one after another.
const QUIET: Duration = Duration::from_millis(120);

/// Files that another program wants to see in `dir`, as often as it asks.
/// Call this as early as possible: the other side does not wait for long.
pub fn choices(dir: &Path) -> Receiver<Vec<PathBuf>> {
    let (tell, told) = mpsc::channel();
    let dir = dir.to_owned();
    std::thread::spawn(move || {
        // Without this the folder still opens, only nothing is selected.
        let _ = listen(&dir, |files| tell.send(files).is_ok());
    });
    told
}

/// An item list that the shell made.
struct Ids(*mut ITEMIDLIST);

impl Ids {
    /// Every way in which programs name this folder to Windows. For Downloads,
    /// Documents and the like these differ, and Windows does not take one for
    /// the other.
    fn all_of(dir: &Path) -> Vec<Self> {
        let mut all = Vec::<Self>::new();
        let mut add = |ids: Self| {
            if !ids.0.is_null() && all.iter().all(|other| other.bytes() != ids.bytes()) {
                all.push(ids);
            }
        };
        // A separator at the end, as Chrome has it. `C:` alone is no folder.
        add(Self::plain(&dir.join("")));
        add(Self::plain(dir));
        add(Self(unsafe { ILCreateFromPathW(&HSTRING::from(dir)) }));
        let mut parsed = std::ptr::null_mut();
        if unsafe { SHParseDisplayName(&HSTRING::from(dir), None, &mut parsed, 0, None) }.is_ok() {
            add(Self(parsed));
        }
        // Telegram names only the file, and Windows takes the folder from it.
        if let Some(Ok(entry)) = std::fs::read_dir(dir).ok().and_then(|mut all| all.next()) {
            let inside = Self(unsafe { ILCreateFromPathW(&HSTRING::from(entry.path().as_path())) });
            if !inside.0.is_null() && unsafe { ILRemoveLastID(Some(inside.0)) }.as_bool() {
                add(inside);
            }
        }
        all
    }

    fn plain(path: &Path) -> Self {
        let mut ids = std::ptr::null_mut();
        let mut nothing = 0;
        // Without success it stays empty.
        let _ = unsafe { SHGetDesktopFolder() }.and_then(|desktop| unsafe {
            desktop.ParseDisplayName(
                HWND::default(),
                None,
                &HSTRING::from(path),
                None,
                &mut ids,
                &mut nothing,
            )
        });
        Self(ids)
    }

    fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.0.cast(), ILGetSize(Some(self.0)) as usize) }
    }

    fn path(&self) -> Option<PathBuf> {
        use std::os::windows::ffi::OsStringExt;
        unsafe {
            let name = SHGetNameFromIDList(self.0, SIGDN_FILESYSPATH).ok()?;
            let path = std::ffi::OsString::from_wide(name.as_wide());
            CoTaskMemFree(Some(name.0 as *const c_void));
            Some(path.into())
        }
    }
}

impl Drop for Ids {
    fn drop(&mut self) {
        unsafe { ILFree(Some(self.0)) };
    }
}

#[derive(Default)]
struct Chosen {
    files: Vec<PathBuf>,
    last: Option<Instant>,
}

/// What the shell takes for the window of a folder.
/// It asks for a browser first, as in the days when Explorer was one.
#[implement(IWebBrowserApp, IServiceProvider, IShellView, Agile = false)]
struct Folder {
    ids: Ids,
    window: HWND,
    chosen: Rc<RefCell<Chosen>>,
}

/// One entry in the list of the shell. It goes when this goes.
struct Entry {
    windows: IShellWindows,
    cookies: Vec<i32>,
    _window: Hidden,
}

impl Entry {
    fn new(windows: &IShellWindows, ids: Ids, chosen: Rc<RefCell<Chosen>>) -> Result<Self> {
        let window = Hidden::new()?;
        let hwnd = window.0;
        let mut entry = Self {
            windows: windows.clone(),
            cookies: Vec::new(),
            _window: window,
        };
        unsafe {
            let bytes = ids.bytes();
            let place = InitVariantFromBuffer(bytes.as_ptr().cast(), bytes.len() as u32)?;
            let folder: IWebBrowserApp = Folder {
                ids,
                window: hwnd,
                chosen,
            }
            .into();
            let thread = GetCurrentThreadId() as i32;
            let nothing = VARIANT::default();
            let pending = windows.RegisterPending(thread, &place, &nothing, SWC_BROWSER)?;
            entry.cookies.push(pending);
            let cookie = windows.Register(&folder, hwnd.0 as i32, SWC_BROWSER)?;
            if cookie != pending {
                entry.cookies.push(cookie);
            }
            windows.OnNavigate(cookie, &place)?;
        }
        Ok(entry)
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        for cookie in &self.cookies {
            let _ = unsafe { self.windows.Revoke(*cookie) };
        }
    }
}

struct Hidden(HWND);

impl Hidden {
    fn new() -> Result<Self> {
        let (style, class, name) = (WINDOW_EX_STYLE(0), w!("Static"), w!("Pro File"));
        let window = unsafe {
            CreateWindowExW(
                style, class, name, WS_POPUP, 0, 0, 0, 0, None, None, None, None,
            )?
        };
        Ok(Self(window))
    }
}

impl Drop for Hidden {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

struct Com;

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn listen(dir: &Path, mut tell: impl FnMut(Vec<PathBuf>) -> bool) -> Result<()> {
    // The order matters: what is made last goes away first.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let _com = Com;
    let windows: IShellWindows = unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)? };
    let chosen = Rc::new(RefCell::new(Chosen::default()));
    let _entries: Vec<_> = Ids::all_of(dir)
        .into_iter()
        .filter_map(|ids| Entry::new(&windows, ids, chosen.clone()).ok())
        .collect();
    let clock = Hidden::new()?;
    unsafe { SetTimer(Some(clock.0), 1, 40, None) };

    let end = Instant::now() + STAY;
    let mut message = MSG::default();
    while Instant::now() < end && unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        unsafe { DispatchMessageW(&message) };
        let files = {
            let mut chosen = chosen.borrow_mut();
            if chosen.last.is_none_or(|last| last.elapsed() < QUIET) {
                continue;
            }
            chosen.last = None;
            std::mem::take(&mut chosen.files)
        };
        if !files.is_empty() && !tell(files) {
            break;
        }
    }
    Ok(())
}

impl IDispatch_Impl for Folder_Impl {
    fn GetTypeInfoCount(&self) -> Result<u32> {
        Ok(0)
    }
    fn GetTypeInfo(&self, _: u32, _: u32) -> Result<ITypeInfo> {
        Err(E_NOTIMPL.into())
    }
    fn GetIDsOfNames(
        &self,
        _: *const GUID,
        _: *const windows::core::PCWSTR,
        _: u32,
        _: u32,
        _: *mut i32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Invoke(
        &self,
        _: i32,
        _: *const GUID,
        _: u32,
        _: DISPATCH_FLAGS,
        _: *const DISPPARAMS,
        _: *mut VARIANT,
        _: *mut EXCEPINFO,
        _: *mut u32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

fn program() -> BSTR {
    let path = std::env::current_exe().unwrap_or_default();
    path.to_string_lossy().as_ref().into()
}

impl IWebBrowser_Impl for Folder_Impl {
    fn GoBack(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GoForward(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GoHome(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GoSearch(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Navigate(
        &self,
        _: &BSTR,
        _: *const VARIANT,
        _: *const VARIANT,
        _: *const VARIANT,
        _: *const VARIANT,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Refresh(&self) -> Result<()> {
        Ok(())
    }
    fn Refresh2(&self, _: *const VARIANT) -> Result<()> {
        Ok(())
    }
    fn Stop(&self) -> Result<()> {
        Ok(())
    }
    fn Application(&self) -> Result<IDispatch> {
        self.to_object().cast()
    }
    fn Parent(&self) -> Result<IDispatch> {
        self.to_object().cast()
    }
    fn Container(&self) -> Result<IDispatch> {
        self.to_object().cast()
    }
    fn Document(&self) -> Result<IDispatch> {
        self.to_object().cast()
    }
    fn TopLevelContainer(&self) -> Result<VARIANT_BOOL> {
        Ok(true.into())
    }
    fn Type(&self) -> Result<BSTR> {
        Ok("Pro File".into())
    }
    fn Left(&self) -> Result<i32> {
        Ok(0)
    }
    fn SetLeft(&self, _: i32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Top(&self) -> Result<i32> {
        Ok(0)
    }
    fn SetTop(&self, _: i32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Width(&self) -> Result<i32> {
        Ok(0)
    }
    fn SetWidth(&self, _: i32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Height(&self) -> Result<i32> {
        Ok(0)
    }
    fn SetHeight(&self, _: i32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn LocationName(&self) -> Result<BSTR> {
        Ok(BSTR::new())
    }
    fn LocationURL(&self) -> Result<BSTR> {
        Ok(BSTR::new())
    }
    fn Busy(&self) -> Result<VARIANT_BOOL> {
        Ok(false.into())
    }
}

impl IWebBrowserApp_Impl for Folder_Impl {
    fn Quit(&self) -> Result<()> {
        Ok(())
    }
    fn ClientToWindow(&self, _: *mut i32, _: *mut i32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn PutProperty(&self, _: &BSTR, _: &VARIANT) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetProperty(&self, _: &BSTR) -> Result<VARIANT> {
        Err(E_NOTIMPL.into())
    }
    fn Name(&self) -> Result<BSTR> {
        Ok("Pro File".into())
    }
    fn HWND(&self) -> Result<SHANDLE_PTR> {
        Ok(SHANDLE_PTR(self.window.0 as isize))
    }
    fn FullName(&self) -> Result<BSTR> {
        Ok(program())
    }
    fn Path(&self) -> Result<BSTR> {
        Ok(program())
    }
    fn Visible(&self) -> Result<VARIANT_BOOL> {
        Ok(false.into())
    }
    fn SetVisible(&self, _: VARIANT_BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn StatusBar(&self) -> Result<VARIANT_BOOL> {
        Ok(false.into())
    }
    fn SetStatusBar(&self, _: VARIANT_BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn MenuBar(&self) -> Result<VARIANT_BOOL> {
        Ok(false.into())
    }
    fn SetMenuBar(&self, _: VARIANT_BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn FullScreen(&self) -> Result<VARIANT_BOOL> {
        Ok(false.into())
    }
    fn SetFullScreen(&self, _: VARIANT_BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn StatusText(&self) -> Result<BSTR> {
        Ok(BSTR::new())
    }
    fn SetStatusText(&self, _: &BSTR) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn ToolBar(&self) -> Result<i32> {
        Ok(0)
    }
    fn SetToolBar(&self, _: i32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

impl IServiceProvider_Impl for Folder_Impl {
    /// The shell asks here for the view of the folder.
    fn QueryService(
        &self,
        _: *const GUID,
        wanted: *const GUID,
        found: *mut *mut c_void,
    ) -> Result<()> {
        if wanted.is_null() || found.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { self.QueryInterface(wanted, found) }.ok()
    }
}

impl IOleWindow_Impl for Folder_Impl {
    fn GetWindow(&self) -> Result<HWND> {
        Ok(self.window)
    }
    fn ContextSensitiveHelp(&self, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

impl IShellView_Impl for Folder_Impl {
    fn SelectItem(&self, item: *const ITEMIDLIST, flags: u32) -> Result<()> {
        let has = |flag: i32| flags & flag as u32 != 0;
        let mut chosen = self.chosen.borrow_mut();
        if has(SVSI_DESELECTOTHERS.0) {
            chosen.files.clear();
        }
        if item.is_null() || !has(SVSI_SELECT.0) {
            return Ok(());
        }
        let whole = Ids(unsafe { ILCombine(Some(self.ids.0), Some(item)) });
        if let Some(path) = whole.path().filter(|path| !chosen.files.contains(path)) {
            chosen.files.push(path);
        }
        chosen.last = Some(Instant::now());
        Ok(())
    }

    fn TranslateAccelerator(&self, _: *const MSG) -> HRESULT {
        E_NOTIMPL
    }
    fn EnableModeless(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
    fn UIActivate(&self, _: u32) -> Result<()> {
        Ok(())
    }
    fn Refresh(&self) -> Result<()> {
        Ok(())
    }
    fn CreateViewWindow(
        &self,
        _: Ref<'_, IShellView>,
        _: *const FOLDERSETTINGS,
        _: Ref<'_, IShellBrowser>,
        _: *const RECT,
    ) -> Result<HWND> {
        Err(E_NOTIMPL.into())
    }
    fn DestroyViewWindow(&self) -> Result<()> {
        Ok(())
    }
    fn GetCurrentInfo(&self) -> Result<FOLDERSETTINGS> {
        Ok(FOLDERSETTINGS::default())
    }
    fn AddPropertySheetPages(&self, _: u32, _: LPFNSVADDPROPSHEETPAGE, _: LPARAM) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn SaveViewState(&self) -> Result<()> {
        Ok(())
    }
    fn GetItemObject(&self, _: &_SVGIO, _: *const GUID, _: *mut *mut c_void) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}
