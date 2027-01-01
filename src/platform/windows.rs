//! Windows: voice and sounds (SAPI), toasts, taskbar flash, window raise / topmost, Windows
//! Terminal tabs (UI Automation; opened with `wt`), process liveness, folders.

use crate::state::{editor_title_is, tab_is};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager, ToastNotifier};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::Media::Speech::{ISpVoice, SPF_ASYNC, SPF_IS_FILENAME, SPF_IS_NOT_XML, SpVoice};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW};
use windows::Win32::System::Threading::{GetCurrentProcessId, GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, TerminateProcess};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern, IUIAutomationSelectionItemPattern, IUIAutomationTextPattern, TreeScope_Descendants,
    UIA_ControlTypePropertyId, UIA_InvokePatternId, UIA_SelectionItemPatternId, UIA_TabItemControlTypeId, UIA_TextPatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FLASHW_ALL, FLASHW_TIMERNOFG, FLASHWINFO, FlashWindowEx, GetClassNameW, GetWindowTextW,
    GetWindowThreadProcessId, HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindowVisible, MB_ICONERROR, MB_OK, MessageBoxW, SW_RESTORE, SWP_NOACTIVATE, SWP_NOMOVE,
    GWL_STYLE, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOZORDER, SetWindowLongPtrW, WS_MAXIMIZEBOX, SWP_NOSIZE, SWP_ASYNCWINDOWPOS, GetWindowRect, SetForegroundWindow, SetWindowPos, ShowWindow,
};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{BOOL, HSTRING, w};

type Result<T> = std::result::Result<T, String>;

const AUMID: &str = "AgentSignals";
const TERMINAL_CLASS: &str = "CASCADIA_HOSTING_WINDOW_CLASS";

pub const SOUND_EXTENSIONS: &[&str] = &["wav"];
pub const FINISHED_SOUND: &str = "tada";
/// Windows Terminal finds a bare `claude` only as an .exe, so npm's `claude.cmd` is started by its
/// full path.
pub const CLAUDE_PROGRAMS: &[&str] = &["claude.exe", "claude.cmd", "claude.bat"];

fn env_dir(key: &str) -> PathBuf {
    PathBuf::from(std::env::var(key).unwrap_or_default())
}

pub fn home_dir() -> PathBuf {
    env_dir("USERPROFILE")
}

pub fn data_dir() -> PathBuf {
    std::env::var("APPDATA").map_or_else(|_| PathBuf::from("."), PathBuf::from)
}

/// What Explorer shows for a file: a frame of a video, a document's first page.
pub fn thumbnail(path: &Path, side: i32) -> Option<drawnui::skia::Image> {
    use drawnui::skia::{AlphaType, ColorType, Data, ImageInfo, images};
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDIBits, GetObjectW};
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_THUMBNAILONLY};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let bitmap = item.GetImage(SIZE { cx: side, cy: side }, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        let mut about = BITMAP::default();
        GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some((&raw mut about).cast()));
        let (w, h) = (about.bmWidth, about.bmHeight);
        let mut pixels = vec![0_u8; (w * h * 4) as usize];
        // Rows from the top: a negative height.
        let header = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let dc = CreateCompatibleDC(None);
        let rows = GetDIBits(dc, bitmap, 0, h as u32, Some(pixels.as_mut_ptr().cast()), &mut BITMAPINFO { bmiHeader: header, ..Default::default() }, DIB_RGB_COLORS);
        let _ = (DeleteDC(dc), DeleteObject(bitmap.into()));
        let info = ImageInfo::new((w, h), ColorType::BGRA8888, AlphaType::Opaque, None);
        (rows == h).then(|| images::raster_from_data(&info, Data::new_copy(&pixels), w as usize * 4))?
    }
}

/// Shows a file in its folder.
pub fn reveal(path: &Path) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
}

/// Puts a file on the clipboard, and the picture in it: each program pastes what it can.
pub fn copy_file(path: &Path, image: Option<&drawnui::skia::Image>) -> Result<()> {
    use drawnui::skia::{AlphaType, Color, ColorType, EncodedImageFormat, ImageInfo, surfaces};
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData};
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    const DIB: u32 = 8;
    const HDROP: u32 = 15;
    let mut parts: Vec<(u32, Vec<u8>)> = Vec::new();
    if let Some(image) = image {
        if let Some(png) = image.encode(None, EncodedImageFormat::PNG, None) {
            parts.push((unsafe { RegisterClipboardFormatW(windows::core::w!("PNG")) }, png.as_bytes().to_vec()));
        }
        // Without transparency, for programs that know nothing else; rows from the bottom.
        let (w, h) = (image.width(), image.height());
        let info = ImageInfo::new((w, h), ColorType::BGRA8888, AlphaType::Premul, None);
        let row = w as usize * 4;
        let mut pixels = vec![0_u8; row * h as usize];
        if let Some(mut surface) = surfaces::raster(&info, None, None) {
            surface.canvas().clear(Color::WHITE).draw_image(image, (0, 0), None);
            if surface.read_pixels(&info, &mut pixels, row, (0, 0)) {
                let mut dib = Vec::with_capacity(40 + pixels.len());
                for n in [40, w, h, 1 | 32 << 16, 0, pixels.len() as i32, 0, 0, 0, 0] {
                    dib.extend(n.to_le_bytes());
                }
                pixels.chunks_exact(row).rev().for_each(|line| dib.extend(line));
                parts.push((DIB, dib));
            }
        }
    }
    // DROPFILES: where the names begin, a point, not in the frame, wide letters; then the names.
    let mut files: Vec<u8> = [20, 0, 0, 0, 1_i32].iter().flat_map(|n| n.to_le_bytes()).collect();
    files.extend(path.as_os_str().encode_wide().chain([0, 0]).flat_map(u16::to_le_bytes));
    parts.push((HDROP, files));
    unsafe {
        // Another program may hold it for a moment.
        let mut open = OpenClipboard(None);
        for _ in 0..10 {
            if open.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
            open = OpenClipboard(None);
        }
        open.map_err(|e| e.to_string())?;
        let put = || -> windows::core::Result<()> {
            EmptyClipboard()?;
            for (format, bytes) in &parts {
                let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
                let to = GlobalLock(memory);
                if to.is_null() {
                    return Err(windows::core::Error::from_thread());
                }
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), to.cast(), bytes.len());
                let _ = GlobalUnlock(memory);
                // The clipboard owns the memory from here on.
                SetClipboardData(*format, Some(windows::Win32::Foundation::HANDLE(memory.0)))?;
            }
            Ok(())
        };
        let result = put().map_err(|e| e.to_string());
        let _ = CloseClipboard();
        result
    }
}

/// Browsers that can draw a page into a picture; Edge comes with Windows.
pub fn browsers() -> Vec<PathBuf> {
    let programs = ["Microsoft\\Edge\\Application\\msedge.exe", "Google\\Chrome\\Application\\chrome.exe"];
    programs.iter().flat_map(|p| ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"].map(|dir| env_dir(dir).join(p))).collect()
}

pub fn sound_dirs() -> Vec<PathBuf> {
    vec![PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Media")]
}

/// The native installer's folder and npm's.
pub fn claude_dirs() -> Vec<PathBuf> {
    vec![home_dir().join(".local").join("bin"), env_dir("APPDATA").join("npm")]
}

pub const CODEX_PROGRAMS: &[&str] = &["codex.exe", "codex.cmd", "codex.bat"];

/// Where Codex's installer and npm put it.
pub fn codex_dirs() -> Vec<PathBuf> {
    vec![env_dir("LOCALAPPDATA").join("Programs").join("OpenAI").join("Codex").join("bin"), env_dir("APPDATA").join("npm")]
}

/// Windows Terminal's arguments for a new tab in `window` and `cwd` running `command`. `;`
/// separates Windows Terminal commands, so one in a name or folder is escaped.
fn wt_args(cwd: &str, command: &[String], window: &str, title: Option<&str>) -> Vec<String> {
    let title = title.map(|t| vec!["--title".to_string(), t.to_string()]).unwrap_or_default();
    ["-w", window, "nt", "-d", cwd].iter().map(|a| a.to_string()).chain(title).chain(command.iter().cloned()).map(|a| a.replace(';', "\\;")).collect()
}

/// Child processes without a console window.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// How this build's download on a release is named at the end.
pub const UPDATE_ASSET: &str = if cfg!(target_arch = "aarch64") { "-windows-arm64.exe" } else { "-windows-x64.exe" };

/// A GET through the curl.exe Windows 10 and 11 ship, without a console window.
pub fn http_get(url: &str) -> Result<String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("curl.exe")
        .args(["-sfL", "--max-time", "20", "-H", "User-Agent: AgentSignals", url])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        return Err(format!("curl: {}", out.status));
    }
    String::from_utf8(out.stdout).map_err(|e| e.to_string())
}

/// Saves a download through curl.exe, without a console window.
pub fn download(url: &str, file: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    let status = std::process::Command::new("curl.exe")
        .args(["-sfL", "--max-time", "300", "-H", "User-Agent: AgentSignals", "-o"])
        .arg(file)
        .arg(url)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("curl: {e}"))?;
    if status.success() { Ok(()) } else { Err("the download did not finish".into()) }
}

/// The running exe is renamed (Windows allows that), the new one takes its name, and a hidden
/// PowerShell starts it once this process is gone. The exe's folder must be writable.
pub fn install_update(file: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let old = replaced(&exe);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).map_err(|e| format!("{} cannot be replaced: {e}", exe.display()))?;
    if let Err(e) = std::fs::copy(file, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(format!("{} cannot be written: {e}", exe.display()));
    }
    let _ = std::fs::remove_file(file);
    let script = format!(
        "Wait-Process -Id {} -Timeout 30 -ErrorAction SilentlyContinue; Start-Process -FilePath '{}'",
        std::process::id(),
        exe.display().to_string().replace('\'', "''")
    );
    std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("the new version cannot be started: {e}"))
}

/// The exe an update replaced, next to the new one.
fn replaced(exe: &Path) -> PathBuf {
    exe.with_extension("exe.old")
}

pub fn clean_after_update() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(replaced(&exe));
    }
}

/// Windows' "app mode" is dark (Settings > Personalization > Colors).
pub fn system_dark() -> bool {
    let mut light: u32 = 1;
    let mut size = size_of::<u32>() as u32;
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let err = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some((&raw mut light).cast()), Some(&mut size)) };
    err.is_ok() && light == 0
}

/// The current user's Run key: what Windows starts at sign-in.
const RUN: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

/// Windows starts the app at sign-in (its Run entry is there).
pub fn starts_at_login() -> bool {
    let mut size = 0u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, w!("AgentSignals"), RRF_RT_REG_SZ, None, None, Some(&mut size)) }.is_ok()
}

/// Adds or removes the Run entry that starts this exe, where it is now, at sign-in.
pub fn set_start_at_login(on: bool) -> Result<()> {
    let err = if on {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let command: Vec<u16> = format!("\"{}\"\0", exe.display()).encode_utf16().collect();
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, RUN, w!("AgentSignals"), REG_SZ.0, Some(command.as_ptr().cast()), (command.len() * 2) as u32) }
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, w!("AgentSignals")) }
    };
    if err.is_ok() || !on { Ok(()) } else { Err(format!("the sign-in entry cannot be written: {err:?}")) }
}

/// The folder `agentsignals mcp` is started from: a fixed place on the user's PATH, so an agent's
/// client can start the bridge by name wherever the user keeps the downloaded exe.
fn command_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Programs").join("AgentSignals"))
}

/// The exe agents and hooks run: the copy on the PATH, else this one.
pub fn command_exe() -> Option<PathBuf> {
    let copy = command_dir()?.join("agentsignals.exe");
    if copy.is_file() { Some(copy) } else { std::env::current_exe().ok() }
}

/// Keeps a copy of this exe in `command_dir` (refreshed when this one is newer or a different
/// size) and that folder on the user's PATH. Run off the UI thread: it copies the exe once per build.
pub fn install_command() -> Result<()> {
    let dir = command_dir().ok_or("LOCALAPPDATA is not set")?;
    let target = dir.join("agentsignals.exe");
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if !exe.eq(&target) {
        let (Ok(me), there) = (std::fs::metadata(&exe), std::fs::metadata(&target)) else { return Err("this exe cannot be read".into()) };
        let stale = match there {
            Err(_) => true,
            Ok(t) => t.len() != me.len() || t.modified().ok() < me.modified().ok(),
        };
        if stale {
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            // Bridges agents run hold the old copy. A running exe can be renamed, not replaced:
            // move it aside, put the new one in its place; the old ones go once nothing runs them.
            for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                if e.file_name().to_string_lossy().starts_with("agentsignals.old") {
                    let _ = std::fs::remove_file(e.path());
                }
            }
            let fresh = dir.join("agentsignals.new");
            std::fs::copy(&exe, &fresh).map_err(|e| format!("{}: {e}", fresh.display()))?;
            if target.exists() {
                let aside = dir.join(format!("agentsignals.old-{}", std::process::id()));
                let _ = std::fs::rename(&target, &aside);
            }
            if let Err(e) = std::fs::rename(&fresh, &target) {
                let _ = std::fs::remove_file(&fresh);
                return Err(format!("{}: {e}", target.display()));
            }
        }
    }
    add_to_path(&dir)
}

/// Adds a folder to the user's PATH (HKCU\Environment), once, and tells running programs.
fn add_to_path(dir: &Path) -> Result<()> {
    use windows::Win32::System::Registry::{REG_EXPAND_SZ, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ};
    let key = w!("Environment");
    let mut size = 0u32;
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut path = String::new();
    if unsafe { RegGetValueW(HKEY_CURRENT_USER, key, w!("Path"), flags, None, None, Some(&mut size)) }.is_ok() && size > 2 {
        let mut buf = vec![0u16; size as usize / 2];
        if unsafe { RegGetValueW(HKEY_CURRENT_USER, key, w!("Path"), flags, None, Some(buf.as_mut_ptr().cast()), Some(&mut size)) }.is_ok() {
            path = String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(buf.len())]);
        }
    }
    let wanted = dir.to_string_lossy();
    if path.split(';').any(|p| p.trim_end_matches('\\').eq_ignore_ascii_case(wanted.trim_end_matches('\\'))) {
        return Ok(());
    }
    let joined = if path.is_empty() { wanted.to_string() } else { format!("{};{wanted}", path.trim_end_matches(';')) };
    let value: Vec<u16> = joined.encode_utf16().chain([0]).collect();
    let err = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, w!("Path"), REG_EXPAND_SZ.0, Some(value.as_ptr().cast()), (value.len() * 2) as u32) };
    if err.is_err() {
        return Err(format!("PATH cannot be written: {err:?}"));
    }
    // Programs started from now on (a new terminal, an agent's client) see the new PATH.
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, windows::Win32::Foundation::WPARAM(0), LPARAM(w!("Environment").as_ptr() as isize), SMTO_ABORTIFHUNG, 2000, None);
    }
    Ok(())
}

/// Opens a web address in the default browser.
pub fn open_url(url: &str) {
    let _ = std::process::Command::new("explorer.exe").arg(url).spawn();
}

/// Starts this exe as the app (no arguments), detached from the caller, so it outlives a bridge
/// started by an agent.
pub fn launch_app() -> Result<()> {
    // Through Explorer: a child of this process would inherit the agent's stdio pipes and keep
    // them open after the bridge exits.
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    std::process::Command::new("explorer.exe").arg(exe).spawn().map(|_| ()).map_err(|e| e.to_string())
}

pub fn open_session(cwd: &str, command: &[String], group: Option<&str>, title: Option<&str>) -> Result<()> {
    let mut wt = std::process::Command::new("wt");
    wt.args(wt_args(cwd, command, group.unwrap_or("0"), title));
    crate::restore::without_claude_markers(&mut wt);
    wt.spawn().map(|_| ()).map_err(|e| format!("Windows Terminal (wt) could not start: {e}"))
}

fn msg(e: windows::core::Error) -> String {
    e.message().to_string()
}

/// The COM objects, made once on the worker thread.
pub struct Signals {
    voice: Option<ISpVoice>,
    notifier: Option<ToastNotifier>,
    toasts: RefCell<Vec<ToastNotification>>,
    uia: Option<IUIAutomation>,
}

impl Signals {
    pub fn new() -> Signals {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let voice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL).inspect_err(|e| eprintln!("SAPI voice: {e}")).ok();
            let uia = CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL).inspect_err(|e| eprintln!("UI Automation: {e}")).ok();
            // An unpackaged app shows toasts under an AUMID registered for the current user.
            let key = w!("Software\\Classes\\AppUserModelId\\AgentSignals");
            let name: Vec<u16> = "Agent Signals\0".encode_utf16().collect();
            let err = RegSetKeyValueW(HKEY_CURRENT_USER, key, w!("DisplayName"), REG_SZ.0, Some(name.as_ptr().cast()), (name.len() * 2) as u32);
            if err.is_err() {
                eprintln!("AUMID registration: {err:?}");
            }
            let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))
                .inspect_err(|e| eprintln!("toast notifier: {e}"))
                .ok();
            Signals { voice, notifier, toasts: RefCell::new(Vec::new()), uia }
        }
    }

    /// Queued on the voice after what it is already saying: signals never overlap.
    pub fn sound(&self, wav: &Path) -> Result<()> {
        let voice = self.voice.as_ref().ok_or("no SAPI voice")?;
        unsafe { voice.Speak(&HSTRING::from(wav), (SPF_ASYNC.0 | SPF_IS_FILENAME.0) as u32, None) }.map_err(msg)
    }

    pub fn say(&self, text: &str) -> Result<()> {
        let voice = self.voice.as_ref().ok_or("no SAPI voice")?;
        unsafe { voice.Speak(&HSTRING::from(text), (SPF_ASYNC.0 | SPF_IS_NOT_XML.0) as u32, None) }.map_err(msg)
    }

    /// Shows a toast; `on_click` runs (on a thread pool thread) when the user clicks it.
    pub fn toast(&self, title: &str, text: &str, on_click: Option<Box<dyn Fn() + Send>>) -> Result<()> {
        let notifier = self.notifier.as_ref().ok_or("no toast notifier")?;
        let xml = format!(
            "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
            escape(title),
            escape(text)
        );
        let doc = XmlDocument::new().map_err(msg)?;
        doc.LoadXml(&HSTRING::from(xml)).map_err(msg)?;
        let toast = ToastNotification::CreateToastNotification(&doc).map_err(msg)?;
        if let Some(on_click) = on_click {
            toast
                .Activated(&TypedEventHandler::new(move |_, _| {
                    on_click();
                    Ok(())
                }))
                .map_err(msg)?;
        }
        notifier.Show(&toast).map_err(msg)?;
        // A click reaches the handler only while the toast object lives, in the popup and in the
        // notification center alike.
        // ponytail: the last 50 toasts stay clickable; older ones in the notification center do nothing.
        let mut shown = self.toasts.borrow_mut();
        if shown.len() == 50 {
            shown.remove(0);
        }
        shown.push(toast);
        Ok(())
    }

    /// Selects the Windows Terminal tab titled after the session and brings its window to the
    /// front. False when no tab has that title.
    pub fn focus_tab(&self, name: &str) -> Result<bool> {
        let Some((hwnd, tab)) = self.live_tab(name).map_err(msg)? else { return Ok(false) };
        select(&tab).map_err(msg)?;
        raise(hwnd);
        Ok(true)
    }

    /// Presses the tab's close button: the shell and the Claude session in it end, the tab
    /// goes away. False when no tab has that title.
    pub fn close_tab(&self, name: &str) -> Result<bool> {
        self.close_tab_inner(name).map_err(msg)
    }

    fn close_tab_inner(&self, name: &str) -> windows::core::Result<bool> {
        let Some((_, tab)) = self.live_tab(name)? else { return Ok(false) };
        unsafe {
            let uia = self.uia.as_ref().unwrap();
            let parts = tab.FindAll(TreeScope_Descendants, &uia.CreateTrueCondition()?)?;
            for i in 0..parts.Length()? {
                let part = parts.GetElement(i)?;
                if part.CurrentAutomationId()? == "CloseButton" {
                    part.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?.Invoke()?;
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Flashes the Windows Terminal window holding the tab titled `name` on the taskbar.
    pub fn flash_terminal(&self, name: &str) -> bool {
        let found = self.find_tab(name).ok().flatten();
        if let Some((hwnd, _)) = &found {
            flash(*hwnd);
        }
        found.is_some()
    }

    /// Every Windows Terminal tab: (window number, tab position, title). Tabs of one window share
    /// the number; numbers follow the windows' order on screen at this moment.
    pub fn tab_layout(&self) -> Vec<(u32, u32, String)> {
        let mut out = Vec::new();
        let Some(uia) = self.uia.as_ref() else { return out };
        unsafe {
            // Only the tab items: a window's whole tree holds every pane's text as well.
            let Ok(tabs) = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_TabItemControlTypeId.0)) else { return out };
            for (window, hwnd) in windows_of_class(TERMINAL_CLASS).into_iter().enumerate() {
                let Ok(all) = uia.ElementFromHandle(hwnd).and_then(|e| e.FindAll(TreeScope_Descendants, &tabs)) else { continue };
                for i in 0..all.Length().unwrap_or(0) {
                    let Ok(el) = all.GetElement(i) else { continue };
                    if let Ok(title) = el.CurrentName() {
                        out.push((window as u32, i as u32, title.to_string()));
                    }
                }
            }
        }
        out
    }

    /// The Windows Terminal tab whose title, minus its status marker, is `name`, and its window.
    fn find_tab(&self, name: &str) -> windows::core::Result<Option<(HWND, IUIAutomationElement)>> {
        Ok(self.find_tabs(name)?.into_iter().next())
    }

    /// Every tab with that title, in screen order.
    fn find_tabs(&self, name: &str) -> windows::core::Result<Vec<(HWND, IUIAutomationElement)>> {
        let uia = self.uia.as_ref().ok_or_else(|| windows::core::Error::new(windows::core::HRESULT(-1), "no UI Automation"))?;
        let mut found = Vec::new();
        unsafe {
            let any = uia.CreateTrueCondition()?;
            for hwnd in windows_of_class(TERMINAL_CLASS) {
                let tabs = uia.ElementFromHandle(hwnd)?.FindAll(TreeScope_Descendants, &any)?;
                for i in 0..tabs.Length()? {
                    let tab = tabs.GetElement(i)?;
                    if tab.CurrentControlType()? == UIA_TabItemControlTypeId && tab_is(&tab.CurrentName()?.to_string(), name) {
                        found.push((hwnd, tab));
                    }
                }
            }
        }
        Ok(found)
    }

    /// The tab with that title whose program still runs. A tab whose program ended keeps its
    /// title and restarts the command it was opened with on Enter: focusing it would start a
    /// second copy of the session. With several tabs, each is selected to read its screen
    /// (Windows Terminal exposes only the shown tab's text).
    fn live_tab(&self, name: &str) -> windows::core::Result<Option<(HWND, IUIAutomationElement)>> {
        let tabs = self.find_tabs(name)?;
        if tabs.len() < 2 {
            return Ok(tabs.into_iter().next());
        }
        let first = tabs[0].clone();
        for (hwnd, tab) in tabs {
            select(&tab)?;
            if !self.shown_text(hwnd).is_some_and(|t| ended(&t)) {
                return Ok(Some((hwnd, tab)));
            }
        }
        Ok(Some(first))
    }

    /// The text on screen in the window's shown tab.
    fn shown_text(&self, hwnd: HWND) -> Option<String> {
        let uia = self.uia.as_ref()?;
        for _ in 0..2 {
            let text = unsafe {
                uia.CreateTrueCondition().and_then(|any| uia.ElementFromHandle(hwnd)?.FindAll(TreeScope_Descendants, &any)).and_then(|all| {
                    for i in 0..all.Length()? {
                        let el = all.GetElement(i)?;
                        if el.CurrentClassName()? == "TermControl" {
                            return Ok(Some(el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)?.DocumentRange()?.GetText(-1)?.to_string()));
                        }
                    }
                    Ok(None)
                })
            };
            match text {
                Ok(t) => return t,
                // The tab switch is still under way.
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
            }
        }
        None
    }
}

fn select(tab: &IUIAutomationElement) -> windows::core::Result<()> {
    unsafe { tab.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)?.Select() }
}

/// A tab whose program ended: Windows Terminal writes "[process exited with code 1 (0x00000001)]"
/// (often over the program's last screen line) and a line about Ctrl+D. The words come in the
/// terminal's language; "(0x" with 8 hex digits and ")" inside the brackets does not.
fn ended(screen: &str) -> bool {
    let code = |line: &str| {
        line.match_indices("(0x").any(|(i, _)| {
            let rest = &line[i + 3..];
            line[..i].contains('[') && rest.get(8..9) == Some(")") && rest[..8].bytes().all(|b| b.is_ascii_hexdigit()) && rest[9..].contains(']')
        })
    };
    screen.lines().map(str::trim).filter(|l| !l.is_empty()).rev().take(3).any(code)
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The visible top-level windows of a class.
fn windows_of_class(class: &str) -> Vec<HWND> {
    let mut found = (class.to_string(), Vec::new());
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let (class, found) = unsafe { &mut *(lparam.0 as *mut (String, Vec<HWND>)) };
        let mut buf = [0u16; 128];
        let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
        if String::from_utf16_lossy(&buf[..n]) == *class && unsafe { IsWindowVisible(hwnd) }.as_bool() {
            found.push(hwnd);
        }
        true.into()
    }
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut _ as isize));
    }
    found.1
}

/// This app's main window (the engine does not hand it out).
/// Found by its title: winit also keeps a visible, unowned helper window ("Winit Thread Event
/// Target") in the process, which "the first visible window" could pick instead.
fn own_window() -> Option<HWND> {
    let mut found: Option<HWND> = None;
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let found = unsafe { &mut *(lparam.0 as *mut Option<HWND>) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid != unsafe { GetCurrentProcessId() } {
            return true.into();
        }
        let mut buf = [0u16; 128];
        let n = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
        // The title can carry memory and CPU use after the name.
        let text = String::from_utf16_lossy(&buf[..n]);
        if text == crate::window_title() || text.starts_with(&format!("{} · RAM", crate::window_title())) {
            *found = Some(hwnd);
            return false.into();
        }
        true.into()
    }
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut _ as isize));
    }
    found
}

/// Flashes this app's taskbar button.
pub fn flash_app() {
    if let Some(hwnd) = own_window() {
        flash(hwnd);
    }
}

/// Brings this app's window to the front.
pub fn raise_app() {
    if let Some(hwnd) = own_window() {
        raise(hwnd);
    }
}

/// Flashes the taskbar button until the window comes to the front.
fn flash(hwnd: HWND) {
    let info = FLASHWINFO {
        cbSize: size_of::<FLASHWINFO>() as u32,
        hwnd,
        dwFlags: FLASHW_ALL | FLASHW_TIMERNOFG,
        uCount: 0,
        dwTimeout: 0,
    };
    unsafe {
        let _ = FlashWindowEx(&info);
    }
}

/// Restores and activates a window. Windows may refuse to let a background app take the
/// foreground; the taskbar button then flashes instead.
fn raise(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        if !SetForegroundWindow(hwnd).as_bool() {
            flash(hwnd);
        }
    }
}

/// Brings to the front the VS Code window that has `cwd` open. False when no VS Code window shows
/// that folder in its title.
pub fn focus_editor(cwd: &str) -> Result<bool> {
    let mut found = (cwd.to_string(), None::<HWND>);
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let (cwd, found) = unsafe { &mut *(lparam.0 as *mut (String, Option<HWND>)) };
        let mut buf = [0u16; 512];
        let n = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
        if unsafe { IsWindowVisible(hwnd) }.as_bool() && editor_title_is(&String::from_utf16_lossy(&buf[..n]), cwd) {
            *found = Some(hwnd);
            return false.into();
        }
        true.into()
    }
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut _ as isize));
    }
    Ok(found.1.map(raise).is_some())
}

/// A blocking error message, for when the app cannot start.
pub fn error_box(text: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(crate::TITLE), MB_OK | MB_ICONERROR);
    }
}

/// Takes the maximize button off this app's window; without it Windows also skips maximizing on a
/// title bar double-click and on a drag to the top of the screen.
pub fn no_maximize() {
    let Some(hwnd) = own_window() else { return };
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        SetWindowLongPtrW(hwnd, GWL_STYLE, style & !(WS_MAXIMIZEBOX.0 as isize));
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE);
    }
}

/// The window's title bar dark or light as the app's theme; `None`: as the system's apps are.
pub fn set_title_bar(dark: Option<bool>) {
    use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
    let Some(hwnd) = own_window() else { return };
    let value = BOOL::from(dark.unwrap_or_else(system_dark));
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const value).cast(), size_of::<BOOL>() as u32);
        // The title bar repaints with the frame.
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE);
    }
}

/// Keeps this app's window above all others, or not.
pub fn set_topmost(on: bool) {
    let Some(hwnd) = own_window() else { return };
    let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    unsafe {
        let _ = SetWindowPos(hwnd, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// Makes the inside of the app's window `width` x `height` points, its top left corner kept where
/// the screen has room; where it has none the window moves left or up, and back when it shrinks.
pub fn resize_window(width: f32, height: f32) {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    /// Where the last growth left the window, and how far it moved it.
    static MOVED: std::sync::Mutex<((i32, i32), (i32, i32))> = std::sync::Mutex::new(((0, 0), (0, 0)));
    let Some(hwnd) = own_window() else { return };
    let (mut now, mut inside, mut info) = (RECT::default(), RECT::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() });
    unsafe {
        if GetWindowRect(hwnd, &mut now).is_err() || GetClientRect(hwnd, &mut inside).is_err() || !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() {
            return;
        }
        let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let screen = info.rcWork;
        // The frame around the inside stays as it is.
        let w = (now.right - now.left - inside.right + (width * scale).round() as i32).clamp(200, screen.right - screen.left);
        let h = (now.bottom - now.top - inside.bottom + (height * scale).round() as i32).clamp(200, screen.bottom - screen.top);
        let mut moved = MOVED.lock().unwrap();
        let (mut x, mut y) = (now.left, now.top);
        if w > now.right - now.left {
            // A window partly off the screen already stays there: only the new part has to fit.
            x = x.min((screen.right - w).max(screen.left));
            y = y.min((screen.bottom - h).max(screen.top));
            *moved = ((x, y), (now.left - x, now.top - y));
        } else if w < now.right - now.left && (x, y) == moved.0 {
            (x, y) = (x + moved.1.0, y + moved.1.1);
        }
        // Asynchronous: the window's own thread applies it, this one does not wait for it.
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
    }
}

/// When the process started, epoch ms.
pub fn process_started_ms(pid: u32) -> Option<u64> {
    // A FILETIME counts 100 ns steps since 1601; 1970 is 11 644 473 600 s later.
    process_filetime(pid).and_then(|t| (t / 10_000).checked_sub(11_644_473_600_000))
}

fn process_filetime(pid: u32) -> Option<u64> {
    use windows::Win32::Foundation::FILETIME;
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut created, mut exited, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let read = GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user).is_ok();
        let _ = CloseHandle(handle);
        read.then(|| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
    }
}

/// Ends a process (a background job the user chose to stop).
pub fn end_process(pid: u32) -> Result<()> {
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, false, pid).map_err(msg)?;
        let ended = TerminateProcess(handle, 1).map_err(msg);
        let _ = CloseHandle(handle);
        ended
    }
}

/// When the computer started, epoch ms.
pub fn boot_ms() -> Option<u64> {
    let up = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() };
    Some(crate::state::now_ms().saturating_sub(up))
}

/// Other running copies of this program (bridges agents started), by process id.
pub fn other_copies() -> Vec<u32> {
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    let me = std::process::id();
    let mut out = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            if e.th32ProcessID != me && String::from_utf16_lossy(&e.szExeFile[..len]).eq_ignore_ascii_case("agentsignals.exe") {
                out.push(e.th32ProcessID);
            }
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// The process that started `pid`.
pub fn parent_pid(pid: u32) -> Option<u32> {
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = None;
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            if e.th32ProcessID == pid {
                found = Some(e.th32ParentProcessID).filter(|p| *p != 0);
                break;
            }
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
        found
    }
}

pub fn pid_alive(pid: u32) -> bool {
    const STILL_ACTIVE: u32 = 259;
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut code = 0u32;
        let alive = GetExitCodeProcess(handle, &mut code).is_ok() && code == STILL_ACTIVE;
        let _ = CloseHandle(handle);
        alive
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn ended_tab() {
        assert!(ended("[process exited with code 1 (0x00000001)]
You can now close this terminal with Ctrl+D, or press Enter to restart.
  "));
        assert!(ended("[Verarbeitung des Prozesses mit Code 1 (0x00000001) beendet]
Sie können dieses Terminal jetzt mit STRG+D schließen oder zum Neustart die EINGABETASTE drücken.
"));
        assert!(ended("[已退出进程，代码为 3221225786 (0xc000013a)]
现在可以使用Ctrl+D关闭此终端，或按 Enter 重新启动。"));
        assert!(ended("❯
[process exited with code 4294967295 (0xffffffff)]──────────
You can now close this terminal with Ctrl+D, or press Enter to restart."));
        assert!(!ended("  ⏵⏵ bypass permissions on (shift+tab to cycle) · ← 3 agents"));
        assert!(!ended("[process exited with code 1 (0x00000001)]
more
output
after"));
    }

    /// Stop job ends the process.
    #[test]
    fn ends_a_process() {
        let mut child = std::process::Command::new("ping").args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        assert!(pid_alive(child.id()));
        end_process(child.id()).unwrap();
        let _ = child.wait();
        assert!(!pid_alive(child.id()));
    }

    #[test]
    fn terminal_command() {
        let command: Vec<String> = [r"C:\Users\me\.local\bin\claude.exe", "--resume", "abc", "-n", "api-server"].map(String::from).to_vec();
        assert_eq!(
            wt_args(r"C:\Work", &command, "agents-1", None).join(" "),
            r"-w agents-1 nt -d C:\Work C:\Users\me\.local\bin\claude.exe --resume abc -n api-server"
        );
        // `;` would start a second Windows Terminal command.
        let odd = wt_args(r"C:\x;y", &["claude".into(), "-n".into(), "a; b".into()], "0", None);
        assert!(odd.contains(&r"C:\x\;y".to_string()) && odd.contains(&r"a\; b".to_string()));
    }

    /// Opens a real Windows Terminal tab with a stand-in for claude that writes down how it was
    /// started: one tab, the right folder, the name in one piece. Run by hand:
    /// `cargo test --release -- --ignored windows_terminal`.
    #[test]
    #[ignore]
    fn windows_terminal_starts_the_session() {
        let root = std::env::temp_dir().join(format!("agentsignals-test-{}-wt", std::process::id()));
        let (bin, folder, log) = (root.join("fake bin"), root.join("my work; folder"), root.join("log.txt"));
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        // Like npm's claude.cmd; logs its arguments and folder, then the tab closes by itself.
        std::fs::write(bin.join("claude.cmd"), format!("@echo ARGS=[%*] CWD=[%CD%]>> \"{}\"\r\n", log.display())).unwrap();
        let command: Vec<String> = [bin.join("claude.cmd").to_string_lossy().into_owned(), "--resume".into(), "abc".into(), "-n".into(), "my name; two".into()].to_vec();
        open_session(&folder.to_string_lossy(), &command, Some("agents-signals-test"), None).unwrap();
        let mut text = String::new();
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(200));
            text = std::fs::read_to_string(&log).unwrap_or_default();
            if !text.is_empty() {
                break;
            }
        }
        std::thread::sleep(Duration::from_secs(1));
        let text = std::fs::read_to_string(&log).unwrap_or(text);
        assert_eq!(text.lines().count(), 1, "one tab started: {text}");
        assert!(text.contains("--resume abc -n \"my name; two\""), "{text}");
        assert!(text.contains(&format!("CWD=[{}]", folder.display())), "{text}");
        let _ = std::fs::remove_dir_all(root);
    }
}

/// Memory in use and CPU busy, in percent; CPU is measured since the last call (`prev` keeps its
/// counters), so the first call gives memory and 0.
pub fn system_usage(prev: &mut Option<(u64, u64)>) -> Option<(f64, f64)> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut mem = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut mem) }.ok()?;
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { windows::Win32::System::Threading::GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    let t = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    // Kernel time includes idle time.
    let (idle, total) = (t(idle), t(kernel) + t(user));
    let cpu = match prev.replace((idle, total)) {
        Some((i0, t0)) if total > t0 => 100.0 * (1.0 - (idle - i0) as f64 / (total - t0) as f64),
        _ => 0.0,
    };
    Some((f64::from(mem.dwMemoryLoad), cpu.clamp(0.0, 100.0)))
}

/// Sets the app window's title; false when the window is not there yet.
pub fn set_title(title: &str) -> bool {
    let Some(hwnd) = own_window() else { return false };
    unsafe { windows::Win32::UI::WindowsAndMessaging::SetWindowTextW(hwnd, &HSTRING::from(title)) }.is_ok()
}

/// Writes `lines` to a Claude Code session's inbox (a named pipe).
pub fn post_to_inbox(socket: &str, lines: &str) -> Result<()> {
    use std::io::Write;
    let mut pipe = std::fs::OpenOptions::new().write(true).open(socket).map_err(|e| e.to_string())?;
    pipe.write_all(lines.as_bytes()).map_err(|e| e.to_string())
}

/// Types the user's message into the console `pid` runs in. A short-lived copy of this program does it
/// (`agentsignals type <pid>`, the text on its standard input): a process has one console at a time,
/// and closing that console ends every process in it.
pub fn type_into(pid: u32, text: &str) -> Result<crate::typing::Typed> {
    use crate::typing::Typed;
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 8;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut child = std::process::Command::new(exe)
        .args(["type", &pid.to_string()])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(DETACHED_PROCESS)
        .spawn()
        .map_err(|e| e.to_string())?;
    child.stdin.take().ok_or("no standard input")?.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    match child.wait().map_err(|e| e.to_string())?.code() {
        Some(0) => Ok(Typed::Sent),
        Some(2) => Ok(Typed::NotNow),
        Some(3) => Ok(Typed::Stands),
        code => Err(format!("its console did not take the text ({code:?})")),
    }
}

/// The copy `type_into` starts: 0 sent, 2 not now, 3 typed and left standing, 1 failed. Only for
/// the app itself: what it types counts as the user's own words, so no agent may start it.
pub fn type_here(pid: &str) -> i32 {
    use std::io::Read;
    let parent = parent_pid(unsafe { GetCurrentProcessId() }).and_then(program);
    if parent.is_none() || parent != program(unsafe { GetCurrentProcessId() }) {
        return 1;
    }
    let mut text = String::new();
    let (Ok(pid), Ok(_)) = (pid.parse(), std::io::stdin().read_to_string(&mut text)) else { return 1 };
    match type_to(pid, &text) {
        Ok(crate::typing::Typed::Sent) => 0,
        Ok(crate::typing::Typed::NotNow) => 2,
        Ok(crate::typing::Typed::Stands) => 3,
        Err(_) => 1,
    }
}

/// The file a process runs.
fn program(pid: u32) -> Option<String> {
    use windows::Win32::System::Threading::{PROCESS_NAME_WIN32, QueryFullProcessImageNameW};
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let read = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(handle);
        read.ok()?;
    }
    Some(String::from_utf16_lossy(&buf[..len as usize]).to_lowercase())
}

/// Joins the console of `pid` and types there.
fn type_to(pid: u32, text: &str) -> Result<crate::typing::Typed> {
    use windows::Win32::System::Console::{AttachConsole, FreeConsole, SetConsoleCtrlHandler};
    unsafe {
        let _ = FreeConsole();
        AttachConsole(pid).map_err(msg)?;
        // Ctrl+C in that terminal is not for this process.
        let _ = SetConsoleCtrlHandler(None, true);
    }
    let open = |name: &str| std::fs::OpenOptions::new().read(true).write(true).open(name).map_err(|e| format!("{name}: {e}"));
    let typed = (|| crate::typing::send(&mut Console { input: open("CONIN$")?, output: open("CONOUT$")? }, text))();
    let _ = unsafe { FreeConsole() };
    typed
}

struct Console {
    input: std::fs::File,
    output: std::fs::File,
}

impl Console {
    fn press(&mut self, keys: &[(u16, u16, u32)]) -> Result<()> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::Console::{INPUT_RECORD, INPUT_RECORD_0, KEY_EVENT, KEY_EVENT_RECORD, KEY_EVENT_RECORD_0, WriteConsoleInputW};
        let records: Vec<INPUT_RECORD> = keys
            .iter()
            .flat_map(|key| [(key, true), (key, false)])
            .map(|(&(code, unit, state), down)| INPUT_RECORD {
                EventType: KEY_EVENT as u16,
                Event: INPUT_RECORD_0 {
                    KeyEvent: KEY_EVENT_RECORD { bKeyDown: down.into(), wRepeatCount: 1, wVirtualKeyCode: code, wVirtualScanCode: 0, uChar: KEY_EVENT_RECORD_0 { UnicodeChar: unit }, dwControlKeyState: state },
                },
            })
            .collect();
        let mut written = 0;
        unsafe { WriteConsoleInputW(HANDLE(self.input.as_raw_handle()), &records, &mut written) }.map_err(msg)
    }
}

impl crate::typing::Terminal for Console {
    fn screen(&mut self) -> Result<(Vec<String>, Option<bool>)> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::Console::{CONSOLE_SCREEN_BUFFER_INFO, COORD, GetConsoleScreenBufferInfo, ReadConsoleOutputCharacterW};
        let handle = HANDLE(self.output.as_raw_handle());
        let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
        unsafe { GetConsoleScreenBufferInfo(handle, &mut info) }.map_err(msg)?;
        let mut rows = Vec::new();
        for y in info.srWindow.Top..=info.srWindow.Bottom {
            let mut row = vec![0u16; info.dwSize.X.max(0) as usize];
            let mut read = 0;
            unsafe { ReadConsoleOutputCharacterW(handle, &mut row, COORD { X: 0, Y: y }, &mut read) }.map_err(msg)?;
            rows.push(String::from_utf16_lossy(&row[..read as usize]).trim_end().to_string());
        }
        let line = rows.get((info.dwCursorPosition.Y - info.srWindow.Top).max(0) as usize);
        let at_start = info.dwCursorPosition.X == 2 && line.is_some_and(|l| l.starts_with('❯'));
        Ok((rows, Some(at_start)))
    }

    fn keys(&mut self, text: &str) -> Result<()> {
        // A new line in the prompt is Ctrl+J.
        let keys: Vec<(u16, u16, u32)> = text.encode_utf16().map(|u| if u == 10 { (b'J' as u16, 10, 8) } else { (0, u, 0) }).collect();
        self.press(&keys)
    }

    fn enter(&mut self) -> Result<()> {
        self.press(&[(13, 13, 0)])
    }

    fn erase(&mut self, count: usize) -> Result<bool> {
        for _ in 0..count.div_ceil(12) {
            self.press(&[(8, 8, 0); 12])?;
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
        Ok(true)
    }
}

/// Values of `names` in another process's environment (one of this user's processes), read-only:
/// its process block, as Process Explorer shows it. None when it cannot be read.
pub fn process_env(pid: u32, names: &[&str]) -> Option<Vec<Option<String>>> {
    use windows::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
    use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows::Win32::System::Threading::{PROCESS_BASIC_INFORMATION, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ};
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid).ok()?;
        let read = |addr: usize, buf: &mut [u8]| ReadProcessMemory(handle, addr as *const _, buf.as_mut_ptr().cast(), buf.len(), None).is_ok();
        let result = (|| {
            let mut info = PROCESS_BASIC_INFORMATION::default();
            let mut len = 0u32;
            NtQueryInformationProcess(handle, ProcessBasicInformation, (&mut info as *mut PROCESS_BASIC_INFORMATION).cast(), std::mem::size_of::<PROCESS_BASIC_INFORMATION>() as u32, &mut len).ok().ok()?;
            let ptr = |addr: usize| {
                let mut b = [0u8; 8];
                read(addr, &mut b).then(|| usize::from_le_bytes(b))
            };
            // 64-bit layouts: PEB.ProcessParameters at 0x20; in it Environment at 0x80 and
            // EnvironmentSize at 0x3F0.
            let params = ptr(info.PebBaseAddress as usize + 0x20)?;
            let env = ptr(params + 0x80)?;
            let size = ptr(params + 0x3F0)?.min(1 << 20);
            let mut bytes = vec![0u8; size];
            if !read(env, &mut bytes) {
                return None;
            }
            let wide: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let text = String::from_utf16_lossy(&wide);
            Some(names.iter().map(|n| text.split('\0').find_map(|kv| kv.strip_prefix(n)?.strip_prefix('=').map(String::from))).collect())
        })();
        let _ = CloseHandle(handle);
        result
    }
}

#[cfg(test)]
mod env_tests {
    #[test]
    fn reads_own_environment() {
        // SAFETY of the test: this process's own block.
        unsafe { std::env::set_var("AS_ENV_PROBE", "x1") };
        let got = super::process_env(std::process::id(), &["AS_ENV_PROBE", "AS_NOT_SET"]).unwrap();
        assert_eq!(got, vec![Some("x1".to_string()), None]);
    }

    /// Takes the clipboard of whoever runs it: `cargo test -- --ignored copies_a_picture`.
    #[test]
    #[ignore]
    fn copies_a_picture() {
        let path = std::fs::canonicalize("assets/map/lily-coral.png").unwrap();
        let path = std::path::PathBuf::from(path.to_string_lossy().trim_start_matches(r"\\?\"));
        let image = drawnui::skia::Image::from_encoded(drawnui::skia::Data::new_copy(&std::fs::read(&path).unwrap()));
        super::copy_file(&path, image.as_ref()).unwrap();
    }

    /// Types `AS_TEXT` into the console of `AS_PID`. It leaves its own console: start it on its own.
    #[test]
    #[ignore]
    fn types_to_a_console() {
        let pid: u32 = std::env::var("AS_PID").unwrap().parse().unwrap();
        let typed = super::type_to(pid, &std::env::var("AS_TEXT").unwrap());
        std::fs::write(std::env::var("AS_OUT").unwrap(), format!("{typed:?}")).unwrap();
    }

    #[test]
    #[ignore]
    fn probe_pid() {
        let pid: u32 = std::env::var("AS_PID").unwrap().parse().unwrap();
        let got = super::process_env(pid, &["CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_SESSION_ID"]);
        println!("probe {got:?}");
    }
}

/// Brings the Claude (`claude`) or Codex desktop app's window to the front: a visible, titled
/// window of a process from its Store package ("Claude_" or "OpenAI.Codex_"). False when it is not open.
pub fn focus_app(claude: bool) -> Result<bool> {
    use windows::Win32::System::Threading::{PROCESS_NAME_WIN32, QueryFullProcessImageNameW};
    let mut found: (&str, Option<HWND>) = (if claude { "\\WindowsApps\\Claude_" } else { "\\OpenAI.Codex_" }, None);
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let (marker, found) = unsafe { &mut *(lparam.0 as *mut (&str, Option<HWND>)) };
        let mut title = [0u16; 8];
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() || unsafe { GetWindowTextW(hwnd, &mut title) } == 0 {
            return true.into();
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else { return true.into() };
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len) }.is_ok();
        let _ = unsafe { CloseHandle(handle) };
        if ok && String::from_utf16_lossy(&buf[..len as usize]).contains(*marker) {
            *found = Some(hwnd);
            return false.into();
        }
        true.into()
    }
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut _ as isize));
    }
    Ok(found.1.map(raise).is_some())
}
