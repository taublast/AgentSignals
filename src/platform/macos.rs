//! macOS: sounds and voice (`afplay` / `say`, one queue so signals never overlap), notifications
//! (`display notification`), Dock icon attention, window raise / floating level, Terminal.app tabs
//! (AppleScript), process liveness, folders.
//!
//! Terminal.app is driven through `osascript`, which needs Automation permission for Terminal
//! (System Settings > Privacy & Security > Automation). Denied, the tab calls return an error
//! saying so rather than looking like "no such tab".

use crate::state::tab_is;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Sender, channel};

type Result<T> = std::result::Result<T, String>;

/// Field and record separators for the AppleScript tab listing: titles are free text, so the
/// separators are characters a tab title cannot hold.
const FIELD: char = '\u{1}';
const RECORD: char = '\u{2}';

pub const SOUND_EXTENSIONS: &[&str] = &["aiff", "wav"];
pub const FINISHED_SOUND: &str = "Glass";
/// How this build's download on a release is named at the end.
pub const UPDATE_ASSET: &str = "-macos-universal.zip";

/// A GET through the system's curl.
pub fn http_get(url: &str) -> Result<String> {
    let out = Command::new("/usr/bin/curl")
        .args(["-sfL", "--max-time", "20", "-H", "User-Agent: AgentSignals", url])
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        return Err(format!("curl: {}", out.status));
    }
    String::from_utf8(out.stdout).map_err(|e| e.to_string())
}

/// Saves a download through the system's curl.
pub fn download(url: &str, file: &Path) -> Result<()> {
    let status = Command::new("/usr/bin/curl")
        .args(["-sfL", "--max-time", "300", "-H", "User-Agent: AgentSignals", "-o"])
        .arg(file)
        .arg(url)
        .status()
        .map_err(|e| format!("curl: {e}"))?;
    if status.success() { Ok(()) } else { Err("the download did not finish".into()) }
}

/// Unzips the release into a hidden folder next to the running app bundle (the same disk, so both
/// moves are renames, also on an external disk), moves the running bundle aside into it and the new
/// one into its place, and a shell opens it once this process is gone. Only for the app bundle: a
/// bare `cargo run` program has no bundle to replace.
pub fn install_update(zip: &Path) -> Result<()> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let bundle = exe.ancestors().nth(3).filter(|b| b.extension().is_some_and(|e| e == "app")).ok_or("not running from the app")?.to_path_buf();
    let work = update_folder(&bundle);
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| format!("{} cannot be written: {e}", work.display()))?;
    let unpacked = work.join("new");
    let ok = Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(zip).arg(&unpacked).status().is_ok_and(|s| s.success());
    let _ = std::fs::remove_file(zip);
    let new = std::fs::read_dir(&unpacked)
        .ok()
        .and_then(|d| d.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "app")))
        .filter(|_| ok)
        .ok_or("the download could not be unpacked")?;
    let old = work.join("replaced.app");
    std::fs::rename(&bundle, &old).map_err(|e| format!("{} cannot be replaced: {e}", bundle.display()))?;
    if let Err(e) = std::fs::rename(&new, &bundle) {
        let _ = std::fs::rename(&old, &bundle);
        return Err(format!("{} cannot be written: {e}", bundle.display()));
    }
    let script = format!("while kill -0 {} 2>/dev/null; do sleep 0.2; done; open -n \"$0\"", std::process::id());
    Command::new("/bin/sh")
        .args(["-c", &script])
        .arg(&bundle)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("the new version cannot be started: {e}"))
}

/// The hidden folder an update works in, next to the app bundle.
fn update_folder(bundle: &Path) -> PathBuf {
    bundle.with_file_name(".agentsignals-update")
}

/// The replaced bundle and the unpacked download, gone at the next start.
pub fn clean_after_update() {
    let exe = std::env::current_exe().ok();
    if let Some(bundle) = exe.as_deref().and_then(|e| e.ancestors().nth(3)).filter(|b| b.extension().is_some_and(|e| e == "app")) {
        let _ = std::fs::remove_dir_all(update_folder(bundle));
    }
}

/// macOS' appearance is Dark.
pub fn system_dark() -> bool {
    Command::new("/usr/bin/defaults").args(["read", "-g", "AppleInterfaceStyle"]).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "Dark")
}

/// The LaunchAgent that opens the app at login.
fn login_agent() -> PathBuf {
    home_dir().join("Library").join("LaunchAgents").join("com.appomobi.agentsignals.plist")
}

/// macOS opens the app at login (its LaunchAgent is there).
pub fn starts_at_login() -> bool {
    login_agent().is_file()
}

/// Writes or removes the LaunchAgent that opens this app, where it is now, at login: the app
/// bundle through `open`, a bare program as itself.
pub fn set_start_at_login(on: bool) -> Result<()> {
    let agent = login_agent();
    if !on {
        let _ = std::fs::remove_file(&agent);
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let bundle = exe.ancestors().nth(3).filter(|b| b.extension().is_some_and(|e| e == "app"));
    let escape = |p: &Path| p.display().to_string().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let program = match bundle {
        Some(bundle) => format!("<string>/usr/bin/open</string><string>-a</string><string>{}</string>", escape(bundle)),
        None => format!("<string>{}</string>", escape(&exe)),
    };
    let plist = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>Label</key><string>com.appomobi.agentsignals</string><key>ProgramArguments</key><array>{program}</array><key>RunAtLoad</key><true/></dict></plist>\n"
    );
    let _ = std::fs::create_dir_all(agent.parent().unwrap());
    std::fs::write(&agent, plist).map_err(|e| format!("{} cannot be written: {e}", agent.display()))
}

/// Opens a web address in the default browser.
pub fn open_url(url: &str) {
    let _ = Command::new("open").arg(url).spawn();
}
/// macOS installs it as a plain executable; the native installer and both Homebrew prefixes below.
pub const CLAUDE_PROGRAMS: &[&str] = &["claude"];

pub fn home_dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

/// What Finder shows for a file: a frame of a video, a document's first page.
pub fn thumbnail(path: &Path, side: i32) -> Option<drawnui::skia::Image> {
    let folder = std::env::temp_dir().join("AgentSignals");
    std::fs::create_dir_all(&folder).ok()?;
    Command::new("qlmanage").args(["-t", "-s", &side.to_string(), "-o"]).arg(&folder).arg(path).output().ok()?;
    let made = folder.join(format!("{}.png", path.file_name()?.to_string_lossy()));
    let bytes = std::fs::read(&made).ok()?;
    let _ = std::fs::remove_file(made);
    drawnui::skia::Image::from_encoded(drawnui::skia::Data::new_copy(&bytes))
}

/// Shows a file in its folder.
pub fn reveal(path: &Path) {
    let _ = Command::new("open").arg("-R").arg(path).spawn();
}

/// Puts a picture, or any other file, on the clipboard.
pub fn copy_file(path: &Path, image: Option<&drawnui::skia::Image>) -> Result<()> {
    let mut file = path.to_path_buf();
    let mut what = "set the clipboard to (POSIX file (item 1 of argv))";
    if let Some(png) = image.and_then(|i| i.encode(None, drawnui::skia::EncodedImageFormat::PNG, None)) {
        file = std::env::temp_dir().join("AgentSignals-copy.png");
        std::fs::write(&file, png.as_bytes()).map_err(|e| e.to_string())?;
        what = "set the clipboard to (read (POSIX file (item 1 of argv)) as «class PNGf»)";
    }
    let done = Command::new("osascript").args(["-e", "on run argv", "-e", what, "-e", "end run"]).arg(&file).output().map_err(|e| e.to_string())?;
    if done.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&done.stderr).into_owned()) }
}

/// Browsers that can draw a page into a picture.
pub fn browsers() -> Vec<PathBuf> {
    ["Google Chrome", "Microsoft Edge", "Brave Browser", "Chromium"].map(|name| PathBuf::from(format!("/Applications/{name}.app/Contents/MacOS/{name}"))).to_vec()
}

pub fn data_dir() -> PathBuf {
    let home = home_dir();
    if home.as_os_str().is_empty() { PathBuf::from(".") } else { home.join("Library").join("Application Support") }
}

pub fn sound_dirs() -> Vec<PathBuf> {
    vec![PathBuf::from("/System/Library/Sounds"), home_dir().join("Library").join("Sounds")]
}

/// The native installer's folder, then Homebrew on Apple silicon and on Intel.
pub fn claude_dirs() -> Vec<PathBuf> {
    vec![home_dir().join(".local").join("bin"), PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin")]
}

pub const CODEX_PROGRAMS: &[&str] = &["codex"];

/// Homebrew and npm put Codex where they put Claude Code.
pub fn codex_dirs() -> Vec<PathBuf> {
    claude_dirs()
}

// ---------------------------------------------------------------- AppleScript

/// How long a script is given to answer. The worker thread asks for the tab layout on its way
/// round, so a script that never returns would stop the session list being filled in at all:
/// osascript waits indefinitely for a permission prompt, and a prompt cannot be answered while
/// the screen is locked.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);

/// Runs a script through `osascript`, the script on stdin: `-e` and script files are read as
/// MacRoman on some systems, which mangles the markers in tab titles. Gives up after `PATIENCE`.
fn osascript(script: &str) -> Result<String> {
    let mut osa = Command::new("osascript");
    // No script of ours carries this process's Claude markers into what it starts.
    crate::restore::without_claude_markers(&mut osa);
    let mut child = osa
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("osascript could not start: {e}"))?;
    child.stdin.take().ok_or("osascript has no stdin")?.write_all(script.as_bytes()).map_err(|e| format!("osascript: {e}"))?;
    let deadline = std::time::Instant::now() + PATIENCE;
    let status = loop {
        match child.try_wait().map_err(|e| format!("osascript: {e}"))? {
            Some(status) => break status,
            None if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Terminal did not answer in {}s; a permission prompt may be waiting", PATIENCE.as_secs()));
            }
            None => std::thread::sleep(std::time::Duration::from_millis(25)),
        }
    };
    let read = |pipe: &mut Option<std::process::ChildStdout>| -> String {
        let mut text = String::new();
        if let Some(p) = pipe.as_mut() {
            let _ = std::io::Read::read_to_string(p, &mut text);
        }
        text
    };
    let out = read(&mut child.stdout);
    if status.success() {
        return Ok(out.trim_end().to_string());
    }
    let mut err = String::new();
    if let Some(p) = child.stderr.as_mut() {
        let _ = std::io::Read::read_to_string(p, &mut err);
    }
    Err(script_error(&err))
}

/// An AppleScript failure as something a person can act on. A refused Automation permission is the
/// one worth naming: the message osascript gives for it says only "not allowed".
fn script_error(stderr: &str) -> String {
    let text = stderr.trim().trim_start_matches(|c: char| c.is_ascii_digit() || c == ':').trim();
    let text = text.strip_prefix("execution error:").unwrap_or(text).trim();
    if text.contains("not allowed") || text.contains("-1743") {
        return "Terminal automation not allowed: System Settings > Privacy & Security > Automation".into();
    }
    if text.is_empty() { "osascript failed".into() } else { text.to_string() }
}

/// Text inside an AppleScript string literal.
fn as_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// One word of a shell command line.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// One Terminal.app tab.
struct Tab {
    /// Position of its window among Terminal's windows, front to back, right now.
    window: u32,
    /// Terminal's own window id: indexes move when a window is raised, ids do not.
    window_id: i64,
    /// Position of the tab in its window.
    tab: u32,
    title: String,
    tty: String,
    /// A program runs in it. A tab whose program ended stays open, titled as before ("[Process
    /// completed]"), until it is closed.
    busy: bool,
}

/// Every Terminal.app tab, front window first. No Terminal running is not an error: no tabs.
fn tabs() -> Result<Vec<Tab>> {
    let script = format!(
        r#"if application "Terminal" is not running then return ""
tell application "Terminal"
    set out to ""
    repeat with i from 1 to count of windows
        -- A window that answers no id or tabs (one closing right now, one that is not a terminal
        -- window) is skipped: one such window must not hide every tab of the others.
        try
            set wid to id of window i
            repeat with t from 1 to count of tabs of window i
                try
                    set tb to tab t of window i
                    try
                        set ct to custom title of tb
                    on error
                        set ct to ""
                    end try
                    try
                        set tt to tty of tb
                    on error
                        set tt to ""
                    end try
                    try
                        set bz to busy of tb
                    on error
                        set bz to true
                    end try
                    set out to out & i & "{f}" & wid & "{f}" & t & "{f}" & ct & "{f}" & tt & "{f}" & bz & "{r}"
                end try
            end repeat
        end try
    end repeat
    return out
end tell"#,
        f = FIELD,
        r = RECORD
    );
    let out = osascript(&script)?;
    Ok(out
        .split(RECORD)
        .filter(|r| !r.trim().is_empty())
        .filter_map(|record| {
            let f: Vec<&str> = record.split(FIELD).collect();
            match f.as_slice() {
                [w, id, t, title, tty, busy] => Some(Tab {
                    window: w.trim().parse::<u32>().ok()?.saturating_sub(1),
                    window_id: id.trim().parse().ok()?,
                    tab: t.trim().parse::<u32>().ok()?.saturating_sub(1),
                    title: title.to_string(),
                    tty: tty.trim().to_string(),
                    busy: busy.trim() != "false",
                }),
                _ => None,
            }
        })
        .collect())
}

/// The tab whose title, minus its status marker, is `name`.
/// The tab titled after the session, one whose program still runs first: a tab whose program ended
/// keeps its title.
fn find_tab(name: &str) -> Result<Option<Tab>> {
    let mut found: Vec<Tab> = tabs()?.into_iter().filter(|t| tab_is(&t.title, name)).collect();
    found.sort_by_key(|t| !t.busy);
    Ok(found.into_iter().next())
}

// ------------------------------------------------------------- opening a tab

/// Starts the app the bridge belongs to: its bundle through `open`, else this binary detached.
pub fn launch_app() -> Result<()> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let bundle = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app"));
    let mut app = match bundle {
        Some(b) => {
            let mut c = Command::new("open");
            c.arg(b);
            c
        }
        None => Command::new(&exe),
    };
    crate::restore::without_claude_markers(&mut app);
    app.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// A new Terminal window in `cwd` running `command`, with this process's `CLAUDE*` variables
/// unset: Terminal starts the shell itself, so the variables are dropped in the command line
/// rather than on the child of this process. Every session opens a window of its own (`_group` is
/// not used): putting a tab in a chosen window needs keystroke injection.
///
/// Terminal runs a `.command` file handed over by `open`, not an AppleScript `do script`: macOS
/// counts what a scripted Terminal starts as the scripting app's, so Claude Code's own file access
/// would ask for permissions in Agent Signals' name. Opened as a file, it is Terminal's, like a
/// session started by hand. The file removes itself as it starts.
pub fn open_session(cwd: &str, command: &[String], _group: Option<&str>, title: Option<&str>) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let unset: Vec<String> = crate::restore::claude_markers().iter().map(|k| format!("unset {k};")).collect();
    // A folder that is gone: the home folder (the app does not look, see restore::start_folder).
    let script = format!(
        "#!/bin/sh\nrm -f \"$0\"\n{}{{ cd {} 2>/dev/null || cd; }} && {} exec {}\n",
        title.map_or(String::new(), |t| format!("printf '\\033]0;%s\\007' {}\n", sh_quote(t))),
        sh_quote(cwd),
        unset.join(" "),
        command.iter().map(|a| sh_quote(a)).collect::<Vec<_>>().join(" ")
    );
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let file = std::env::temp_dir().join(format!("agentsignals-{}-{stamp}.command", std::process::id()));
    std::fs::write(&file, script).map_err(|e| format!("{}: {e}", file.display()))?;
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).map_err(|e| format!("{}: {e}", file.display()))?;
    let out = Command::new("/usr/bin/open").args(["-a", "Terminal"]).arg(&file).output().map_err(|e| format!("open: {e}"))?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&file);
        return Err(format!("open: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(())
}

// ------------------------------------------------------------------- signals

/// What the signal thread plays, in the order it was asked for.
enum Utterance {
    Sound(PathBuf),
    Say(String),
}

/// The signal queue. One thread plays sounds and speech one after another, so two signals at once
/// are heard one after the other instead of on top of each other, as a single voice does on
/// Windows.
pub struct Signals {
    queue: Sender<Utterance>,
}

impl Signals {
    pub fn new() -> Signals {
        let (tx, rx) = channel::<Utterance>();
        std::thread::spawn(move || {
            while let Ok(item) = rx.recv() {
                let run = match &item {
                    Utterance::Sound(path) => Command::new("afplay").arg(path).status(),
                    // `--` so a text starting with a dash is spoken, not read as an option.
                    Utterance::Say(text) => Command::new("say").arg("--").arg(text).status(),
                };
                match run {
                    Ok(status) if !status.success() => eprintln!("signal: exit {status}"),
                    Err(e) => eprintln!("signal: {e}"),
                    _ => {}
                }
            }
        });
        Signals { queue: tx }
    }

    /// Queued behind what is already playing. A sound that cannot be played is reported here while
    /// it still can be: once queued, only the file's absence is knowable up front.
    pub fn sound(&self, file: &Path) -> Result<()> {
        if !file.is_file() {
            return Err(format!("{} is not a file", file.display()));
        }
        self.queue.send(Utterance::Sound(file.to_path_buf())).map_err(|_| "the signal thread stopped".into())
    }

    pub fn say(&self, text: &str) -> Result<()> {
        self.queue.send(Utterance::Say(text.to_string())).map_err(|_| "the signal thread stopped".into())
    }

    /// A notification in the corner of the screen. A click on it focuses the session's terminal
    /// tab, as a click on its row does.
    ///
    /// Notification Centre only talks to an application bundle, so a bundled Agent Signals posts
    /// through it and hears the click; run straight from `cargo`, there is no bundle and no bundle
    /// identifier to post under, and the notification goes through AppleScript instead, where a
    /// click can only dismiss it.
    pub fn toast(&self, title: &str, text: &str, on_click: Option<Box<dyn Fn() + Send>>) -> Result<()> {
        if bundled() {
            return notify::post(title, text, on_click);
        }
        let script = format!("display notification {} with title {}", as_string(text), as_string(title));
        osascript(&script).map(|_| ())
    }

    /// Selects the Terminal tab titled after the session and brings its window to the front.
    /// False when no tab has that title.
    pub fn focus_tab(&self, name: &str) -> Result<bool> {
        let Some(tab) = find_tab(name)? else { return Ok(false) };
        // A window in the Dock has to be taken out of it first: neither selecting a tab, nor
        // putting the window first, nor activating Terminal brings a minimized window back, and
        // Terminal would come forward showing nothing.
        let script = format!(
            "tell application \"Terminal\"\n    if miniaturized of window id {id} then set miniaturized of window id {id} to false\n    set selected of tab {t} of window id {id} to true\n    set index of window id {id} to 1\n    activate\nend tell",
            t = tab.tab + 1,
            id = tab.window_id
        );
        osascript(&script)?;
        Ok(true)
    }

    /// Ends the session in the tab titled after it, and takes the tab away when it can.
    ///
    /// Terminal's AppleScript has no "close this tab", so the tab's own shell is ended, which ends
    /// the Claude session in it; its window is then closed when that tab was the only one in it. A
    /// tab that shares a window with others stays behind, emptied.
    /// False when no tab has that title.
    pub fn close_tab(&self, name: &str) -> Result<bool> {
        let Some(tab) = find_tab(name)? else { return Ok(false) };
        if tab.tty.is_empty() {
            return Err("the tab does not say which terminal device it uses".into());
        }
        end_shell(&tab.tty)?;
        // Closing the window is only right while that tab is still the one tab in it.
        let script = format!(
            "tell application \"Terminal\"\n    if (count of tabs of window id {id}) is 1 then\n        close window id {id} saving no\n        return \"closed\"\n    end if\n    return \"emptied\"\nend tell",
            id = tab.window_id
        );
        osascript(&script)?;
        Ok(true)
    }

    /// Every Terminal tab: (window number, tab position, title). Tabs of one window share the
    /// number; numbers follow the windows' order on screen at this moment.
    /// Tabs whose program ended are left out: their title no longer stands for a session.
    pub fn tab_layout(&self) -> Vec<(u32, u32, String)> {
        tabs().unwrap_or_default().into_iter().filter(|t| t.busy).map(|t| (t.window, t.tab, t.title)).collect()
    }

    /// Always false: one application cannot make another's Dock icon jump, so the shared code
    /// falls back to this app's own icon, which is what the user sees and what Recent then says.
    pub fn flash_terminal(&self, _name: &str) -> bool {
        false
    }
}

/// Ends what runs in a terminal device: its session leader, which hangs up its children with it.
fn end_shell(tty: &str) -> Result<()> {
    let device = tty.trim_start_matches("/dev/");
    let out = Command::new("ps")
        .args(["-t", device, "-o", "pid=,stat="])
        .output()
        .map_err(|e| format!("ps: {e}"))?;
    let listing = String::from_utf8_lossy(&out.stdout);
    // "Ss": a session leader. Nothing left to end is success: the tab is already free.
    let leaders: Vec<i32> = listing
        .lines()
        .filter_map(|l| {
            let mut parts = l.split_whitespace();
            let pid = parts.next()?.parse().ok()?;
            parts.next()?.contains('s').then_some(pid)
        })
        .collect();
    for pid in leaders {
        // SIGHUP: what closing a terminal window sends, so shells and Claude Code shut down the
        // way they do by hand.
        unsafe { libc::kill(pid, libc::SIGHUP) };
    }
    Ok(())
}

/// True when the program runs as an application bundle, which Notification Centre needs.
fn bundled() -> bool {
    objc2_foundation::NSBundle::mainBundle().bundleIdentifier().is_some()
}

/// Notification Centre: posting, and the click that comes back.
///
/// Each notification is posted under an identifier of its own, and what to do when it is clicked
/// is kept here against that identifier. The delegate is what Notification Centre calls; it looks
/// the identifier up and runs it. Without a delegate a click only opens the app, which is why the
/// session's tab would not come forward.
mod notify {
    use super::Result;
    use block2::{DynBlock, RcBlock};
    use objc2::rc::Retained;
    use objc2::runtime::ProtocolObject;
    use objc2::{AllocAnyThread, MainThreadMarker, define_class, msg_send};
    use objc2_foundation::{NSError, NSObject, NSObjectProtocol, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationPresentationOptions, UNNotificationRequest,
        UNNotificationResponse, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };
    
    use std::sync::{Mutex, OnceLock};

    type Click = Box<dyn Fn() + Send>;

    /// What to run when a notification is clicked, by its identifier. Notification Centre keeps
    /// notifications after they are posted, so these are kept too; the oldest go first.
    fn waiting() -> &'static Mutex<Vec<(String, Click)>> {
        static WAITING: OnceLock<Mutex<Vec<(String, Click)>>> = OnceLock::new();
        WAITING.get_or_init(|| Mutex::new(Vec::new()))
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "AgentSignalsNotificationDelegate"]
        #[ivars = ()]
        struct Delegate;

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl UNUserNotificationCenterDelegate for Delegate {
            /// A click on the notification, in the corner or in Notification Centre.
            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn did_receive(&self, _center: &UNUserNotificationCenter, response: &UNNotificationResponse, done: &DynBlock<dyn Fn()>) {
                let id = response.notification().request().identifier().to_string();
                let found = waiting().lock().ok().and_then(|mut w| w.iter().position(|(k, _)| *k == id).map(|i| w.remove(i).1));
                if let Some(click) = found {
                    click();
                }
                done.call(());
            }

            /// Show the notification even while Agent Signals is the application in front:
            /// without this, a signal for a session would be silent exactly when the board is
            /// being watched.
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present(&self, _center: &UNUserNotificationCenter, _notification: &UNNotification, done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>) {
                done.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::Sound,));
            }
        }
    );

    /// The delegate, made once and kept for the life of the program.
    fn delegate() -> &'static Mutex<Option<Retained<Delegate>>> {
        static DELEGATE: OnceLock<Mutex<Option<Retained<Delegate>>>> = OnceLock::new();
        DELEGATE.get_or_init(|| Mutex::new(None))
    }

    /// Asks for permission once and takes the clicks. Must run on the main thread.
    fn start(_mtm: MainThreadMarker) {
        let mut held = match delegate().lock() {
            Ok(held) => held,
            Err(_) => return,
        };
        if held.is_some() {
            return;
        }
        let this: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(), init] };
        let center = UNUserNotificationCenter::currentNotificationCenter();
        center.setDelegate(Some(ProtocolObject::from_ref(&*this)));
        // The first time, macOS asks the user; after that this is answered from its own records.
        let answered = RcBlock::new(|granted: objc2::runtime::Bool, error: *mut NSError| {
            if !granted.as_bool() {
                let why = unsafe { error.as_ref() }.map(|e| e.localizedDescription().to_string()).unwrap_or_default();
                eprintln!("notifications not allowed{}{why}", if why.is_empty() { "" } else { ": " });
            }
        });
        center.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &answered);
        *held = Some(this);
    }

    /// Posts one notification and remembers what its click should do.
    pub fn post(title: &str, text: &str, on_click: Option<Click>) -> Result<()> {
        let id = format!("agentsignals-{}-{}", std::process::id(), crate::state::now_ms());
        if let (Some(click), Ok(mut w)) = (on_click, waiting().lock()) {
            // Notification Centre holds a limited number; so does this.
            if w.len() >= 64 {
                drop(w.remove(0));
            }
            w.push((id.clone(), click));
        }
        let (title, text, id) = (title.to_string(), text.to_string(), id);
        let (tell, heard) = std::sync::mpsc::channel();
        super::on_main(move |mtm| {
            start(mtm);
            let content = UNMutableNotificationContent::new();
            content.setTitle(&NSString::from_str(&title));
            content.setBody(&NSString::from_str(&text));
            let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(&id), &content, None);
            let center = UNUserNotificationCenter::currentNotificationCenter();
            let tell = tell.clone();
            let posted = RcBlock::new(move |error: *mut NSError| {
                let problem = unsafe { error.as_ref() }.map(|e| e.localizedDescription().to_string());
                let _ = tell.send(problem);
            });
            center.addNotificationRequest_withCompletionHandler(&request, Some(&posted));
        });
        // Notification Centre answers on a thread of its own; a short wait turns its refusal into
        // an error the shared code can show, and a slow answer is not treated as a failure.
        match heard.recv_timeout(std::time::Duration::from_secs(2)) {
            Ok(Some(problem)) => Err(problem),
            _ => Ok(()),
        }
    }
}

// -------------------------------------------------------------- this app's window

use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication, NSRequestUserAttentionType, NSWindow, NSWindowButton,
    NSWindowCollectionBehavior, NSWindowLevel,
};

/// Runs `work` on the main thread, where AppKit has to be used. The worker thread asks for these,
/// and the main thread is inside the engine's event loop, which drains the main queue.
fn on_main(work: impl FnOnce(MainThreadMarker) + Send + 'static) {
    if let Some(mtm) = MainThreadMarker::new() {
        work(mtm);
        return;
    }
    dispatch2::DispatchQueue::main().exec_async(move || {
        // On the main queue by now.
        work(unsafe { MainThreadMarker::new_unchecked() });
    });
}

/// This app's window, by its title: the engine does not hand it out, and the process holds helper
/// windows of winit's besides.
fn own_window(mtm: MainThreadMarker) -> Option<objc2::rc::Retained<NSWindow>> {
    let app = NSApplication::sharedApplication(mtm);
    // The title can carry memory and CPU use after the name.
    app.windows().into_iter().find(|w| {
        let t = w.title().to_string();
        t == crate::window_title() || t.starts_with(&format!("{} · RAM", crate::window_title()))
    })
}

/// Makes this app's Dock icon jump until the user comes to it.
pub fn flash_app() {
    on_main(|mtm| {
        NSApplication::sharedApplication(mtm).requestUserAttention(NSRequestUserAttentionType::CriticalRequest);
    });
}

/// Brings this app's window to the front.
pub fn raise_app() {
    on_main(|mtm| {
        let app = NSApplication::sharedApplication(mtm);
        if let Some(window) = own_window(mtm) {
            if window.isMiniaturized() {
                window.deminiaturize(None);
            }
            window.orderFrontRegardless();
        }
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
    });
}

/// Takes maximizing away from this app's window: the green button is disabled, and full screen is
/// refused so that the button has nothing else to offer. What is left is the zoom action, which
/// the button also carries: Option and the green button asks for it, and so does a title bar
/// double-click. Dragging to the top of the screen is macOS window tiling, not maximizing, and is
/// left alone.
pub fn no_maximize() {
    on_main(|mtm| {
        let Some(window) = own_window(mtm) else { return };
        // Full screen counts as maximizing. Keep whatever else the behaviour holds: the window is
        // not this app's to configure beyond the one thing being taken away.
        let keep = window.collectionBehavior()
            & !(NSWindowCollectionBehavior::FullScreenPrimary | NSWindowCollectionBehavior::FullScreenAuxiliary);
        window.setCollectionBehavior(keep | NSWindowCollectionBehavior::FullScreenNone);
        if let Some(zoom) = window.standardWindowButton(NSWindowButton::ZoomButton) {
            zoom.setEnabled(false);
        }
    });
}

/// The window's title bar dark or light as the app's theme; `None`: the window follows the
/// system's appearance again. Only a chosen theme sets one: a window with an appearance of its own
/// no longer changes with the system, and the engine learns of system changes from the window.
pub fn set_title_bar(dark: Option<bool>) {
    on_main(move |mtm| {
        let Some(window) = own_window(mtm) else { return };
        // SAFETY: the two appearance names are AppKit's own constants.
        let appearance = dark.and_then(|dark| NSAppearance::appearanceNamed(unsafe { if dark { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } }));
        window.setAppearance(appearance.as_deref());
    });
}

/// Keeps this app's window above all others, or not.
pub fn set_topmost(on: bool) {
    on_main(move |mtm| {
        if let Some(window) = own_window(mtm) {
            // 3: the level AppKit gives floating panels; 0: an ordinary window.
            window.setLevel(if on { 3 } else { 0 } as NSWindowLevel);
        }
    });
}

/// Where `resize_window` put the window, the place it had before, and its size there. Places are the
/// left and the top edge; AppKit counts up from the bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placed {
    at: (f64, f64),
    home: (f64, f64),
    size: (f64, f64),
}

/// The place for a window at `here` that goes from size `was` to `size` on a screen from `left`,
/// `bottom` to `right`. It stays where it is as far as the screen has room; small again, it goes
/// back to where it was, unless the user moved it in between.
fn place(placed: Option<Placed>, here: (f64, f64), was: (f64, f64), size: (f64, f64), (left, bottom, right): (f64, f64, f64)) -> ((f64, f64), Option<Placed>) {
    let near = |p: &Placed| (p.at.0 - here.0).abs() < 1.0 && (p.at.1 - here.1).abs() < 1.0;
    let before = placed.filter(near).unwrap_or(Placed { at: here, home: here, size: was });
    if size.0 <= before.size.0 + 1.0 && size.1 <= before.size.1 + 1.0 {
        return (before.home, None);
    }
    let at = (before.home.0.min((right - size.0).max(left)), before.home.1.max(bottom + size.1));
    (at, Some(Placed { at, ..before }))
}

/// Makes the inside of the app's window `width` x `height` points, its top left corner kept where
/// the screen has room; where it has none the window moves left and up, and back when it shrinks.
pub fn resize_window(width: f32, height: f32) {
    static PLACED: std::sync::Mutex<Option<Placed>> = std::sync::Mutex::new(None);
    on_main(move |mtm| {
        let Some(window) = own_window(mtm) else { return };
        let Some(screen) = window.screen().map(|s| s.visibleFrame()) else { return };
        let mut frame = window.frame();
        let (was, inside) = (frame.size, window.contentRectForFrameRect(frame).size);
        // The frame around the inside stays as it is.
        frame.size.width = (was.width - inside.width + width as f64).clamp(200.0, screen.size.width);
        frame.size.height = (was.height - inside.height + height as f64).clamp(200.0, screen.size.height);
        let here = (frame.origin.x, frame.origin.y + was.height);
        let room = (screen.origin.x, screen.origin.y, screen.origin.x + screen.size.width);
        let mut placed = PLACED.lock().unwrap();
        let (at, now) = place(*placed, here, (was.width, was.height), (frame.size.width, frame.size.height), room);
        *placed = now;
        frame.origin.x = at.0;
        frame.origin.y = at.1 - frame.size.height;
        window.setFrame_display(frame, true);
    });
}

/// The exe agents and hooks run: the bundle's own.
pub fn command_exe() -> Option<PathBuf> {
    std::env::current_exe().ok()
}

/// The app bundle's own exe is the command (`/Applications/Agent Signals.app/Contents/MacOS/agentsignals mcp`): nothing to install.
pub fn install_command() -> Result<()> {
    Ok(())
}

/// A blocking error message, for when the app cannot start. AppleScript shows it: there is no
/// application object yet to hang an alert on.
pub fn error_box(text: &str) {
    let script = format!(
        "display alert {} message {} as critical buttons {{\"OK\"}} default button 1",
        as_string(crate::TITLE),
        as_string(text)
    );
    if osascript(&script).is_err() {
        eprintln!("{}: {text}", crate::TITLE);
    }
}

// ------------------------------------------------------------ VS Code windows

/// Brings forward the VS Code window that has the session's folder open; false when no window has.
///
/// Reading another app's window titles takes one of three permissions, and VS Code narrows them to
/// one. Screen Recording: CGWindowList leaves out every title but our own without it, and it can
/// only tell which window is wanted, never bring it forward. Automation for VS Code: it is not
/// scriptable (no sdef, Cocoa scripting off), so AppleScript can start it and nothing more. That
/// leaves Accessibility, which both reads the titles and raises the one window instead of the whole
/// app; it is asked for once, the first time a VS Code session is clicked. Nothing here opens a
/// window: with no match the answer is false, and the row says so.
pub fn focus_editor(cwd: &str) -> Result<bool> {
    if !ax::trusted() {
        return Err("Accessibility not allowed: System Settings > Privacy & Security > Accessibility".into());
    }
    for pid in vscode_pids() {
        let app = ax::Element::app(pid);
        for window in app.windows() {
            if !window.title().is_some_and(|t| editor_window_is(&t, cwd)) {
                continue;
            }
            // A window in the Dock is brought back first: raising a minimized window does nothing
            // and VS Code would come forward showing another folder.
            window.unminimize();
            window.raise();
            app.bring_forward();
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a window of VS Code's has the session's folder open.
///
/// `state::editor_title_is` reads the Windows title, which ends in the application's name; macOS
/// puts the name in the menu bar instead and separates with an em dash, leaving "file — folder",
/// "folder" or "folder (Workspace)". Both shapes are accepted: these windows are already known to
/// be VS Code's, having come from its own process, so nothing but the folder is left to check.
fn editor_window_is(title: &str, cwd: &str) -> bool {
    let folder = cwd.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("");
    !folder.is_empty()
        && (crate::state::editor_title_is(title, cwd)
            || title
                .split(" — ")
                .flat_map(|part| part.split(" - "))
                .any(|part| part.trim().trim_end_matches(" (Workspace)").eq_ignore_ascii_case(folder)))
}

/// Every process VS Code runs. The helpers live under Contents/Frameworks, so the pattern below
/// finds the one process that has windows; any other would simply answer with none.
fn vscode_pids() -> Vec<i32> {
    let Ok(out) = Command::new("pgrep").args(["-f", "Visual Studio Code.app/Contents/MacOS/"]).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|line| line.trim().parse().ok()).collect()
}

/// The piece of the Accessibility API used above. Attribute and action names are CoreFoundation
/// strings, which `NSString` already is: the two are the same objects, so one is passed as the
/// other. Every value these calls hand back is owned by the caller and released here.
mod ax {
    use objc2::rc::Retained;
    use objc2_foundation::{NSDictionary, NSNumber, NSString};
    use std::ffi::c_void;

    type CFTypeRef = *const c_void;
    const SUCCESS: i32 = 0;

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrustedWithOptions(options: CFTypeRef) -> u8;
        fn AXUIElementCreateApplication(pid: i32) -> CFTypeRef;
        fn AXUIElementCopyAttributeValue(element: CFTypeRef, attribute: CFTypeRef, value: *mut CFTypeRef) -> i32;
        fn AXUIElementSetAttributeValue(element: CFTypeRef, attribute: CFTypeRef, value: CFTypeRef) -> i32;
        fn AXUIElementPerformAction(element: CFTypeRef, action: CFTypeRef) -> i32;
        fn AXUIElementCopyParameterizedAttributeValue(element: CFTypeRef, attribute: CFTypeRef, parameter: CFTypeRef, value: *mut CFTypeRef) -> i32;
        fn AXValueCreate(kind: u32, value: *const c_void) -> CFTypeRef;
        fn AXValueGetValue(value: CFTypeRef, kind: u32, out: *mut c_void) -> u8;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: CFTypeRef);
        fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
        fn CFArrayGetCount(array: CFTypeRef) -> isize;
        fn CFArrayGetValueAtIndex(array: CFTypeRef, index: isize) -> CFTypeRef;
    }

    /// An `NSString` as the CoreFoundation string these calls take.
    fn cf(text: &str) -> (Retained<NSString>, CFTypeRef) {
        let string = NSString::from_str(text);
        let raw = Retained::as_ptr(&string) as CFTypeRef;
        (string, raw)
    }

    /// Whether this app may use the Accessibility API, asking the user for it the first time: the
    /// system shows its own dialog with the way to System Settings, and nothing is asked again
    /// once the answer is given.
    pub fn trusted() -> bool {
        let prompt = NSString::from_str("AXTrustedCheckOptionPrompt");
        let yes = NSNumber::numberWithBool(true);
        let options = NSDictionary::from_slices(&[&*prompt], &[&*yes]);
        unsafe { AXIsProcessTrustedWithOptions(Retained::as_ptr(&options) as CFTypeRef) != 0 }
    }

    /// The same without asking: false until the user gave the permission.
    pub fn allowed() -> bool {
        unsafe { AXIsProcessTrustedWithOptions(std::ptr::null()) != 0 }
    }

    /// The kinds of AXValue read here, by their numbers in AXValue.h, each two 8-byte numbers.
    const POINT: u32 = 1;
    const SIZE: u32 = 2;
    const RANGE: u32 = 4;

    /// An accessibility element: an application, one of its windows, or a part of a window.
    pub struct Element(CFTypeRef);

    impl Element {
        /// The element a process shows its windows through.
        pub fn app(pid: i32) -> Self {
            Self(unsafe { AXUIElementCreateApplication(pid) })
        }

        /// The application's windows, in the order it keeps them; empty for a process that has none
        /// and for one that does not answer at all, a helper or an app still starting up.
        pub fn windows(&self) -> Vec<Element> {
            self.list("AXWindows")
        }

        fn list(&self, attribute: &str) -> Vec<Element> {
            let Some(array) = self.copy(attribute) else { return Vec::new() };
            let count = unsafe { CFArrayGetCount(array.0) };
            (0..count)
                .filter_map(|i| {
                    let item = unsafe { CFArrayGetValueAtIndex(array.0, i) };
                    (!item.is_null()).then(|| Element(unsafe { CFRetain(item) }))
                })
                .collect()
        }

        /// The text areas in it, `deep` levels down.
        pub fn text_areas(&self, deep: u32) -> Vec<Element> {
            self.list("AXChildren")
                .into_iter()
                .flat_map(|part| match part.string("AXRole").as_deref() {
                    Some("AXTextArea") => vec![part],
                    _ if deep > 1 => part.text_areas(deep - 1),
                    _ => Vec::new(),
                })
                .collect()
        }

        /// Left, top, right and bottom, in points from the top left corner of the main screen.
        pub fn bounds(&self) -> Option<[i64; 4]> {
            let ([x, y], [w, h]) = (self.pair::<f64>("AXPosition", POINT)?, self.pair::<f64>("AXSize", SIZE)?);
            Some([x, y, x + w, y + h].map(|v| v.round() as i64))
        }

        /// Where the selection starts and how long it is (0: that is the cursor), in UTF-16 units.
        pub fn selection(&self) -> Option<[isize; 2]> {
            self.pair("AXSelectedTextRange", RANGE)
        }

        /// How much text it holds, in UTF-16 units.
        pub fn length(&self) -> Option<isize> {
            let value = self.copy("AXNumberOfCharacters")?;
            Some(unsafe { &*(value.0 as *const NSNumber) }.integerValue())
        }

        /// A piece of its text, in UTF-16 units.
        pub fn text(&self, start: isize, length: isize) -> Option<String> {
            let range = [start, length];
            let range = Element(unsafe { AXValueCreate(RANGE, range.as_ptr().cast()) });
            let (_name, attribute) = cf("AXStringForRange");
            let mut value: CFTypeRef = std::ptr::null();
            let error = unsafe { AXUIElementCopyParameterizedAttributeValue(self.0, attribute, range.0, &mut value) };
            let value = (error == SUCCESS && !value.is_null()).then_some(Element(value))?;
            Some(unsafe { &*(value.0 as *const NSString) }.to_string())
        }

        fn pair<T: Copy + Default>(&self, attribute: &str, kind: u32) -> Option<[T; 2]> {
            const { assert!(size_of::<T>() == 8) };
            let (value, mut pair) = (self.copy(attribute)?, [T::default(); 2]);
            (unsafe { AXValueGetValue(value.0, kind, pair.as_mut_ptr().cast()) } != 0).then_some(pair)
        }

        /// A window's title, the text shown in its title bar.
        pub fn title(&self) -> Option<String> {
            self.string("AXTitle")
        }

        fn string(&self, attribute: &str) -> Option<String> {
            let value = self.copy(attribute)?;
            Some(unsafe { &*(value.0 as *const NSString) }.to_string())
        }

        /// Takes the window out of the Dock when it is in it.
        pub fn unminimize(&self) {
            let minimized = self.copy("AXMinimized").is_some_and(|v| unsafe { &*(v.0 as *const NSNumber) }.boolValue());
            if minimized {
                self.set("AXMinimized", &NSNumber::numberWithBool(false));
            }
        }

        /// Puts this window in front of the application's others.
        pub fn raise(&self) {
            let (_name, action) = cf("AXRaise");
            unsafe { AXUIElementPerformAction(self.0, action) };
        }

        /// Makes the application the one the user is in.
        pub fn bring_forward(&self) {
            self.set("AXFrontmost", &NSNumber::numberWithBool(true));
        }

        fn copy(&self, attribute: &str) -> Option<Element> {
            let (_name, attribute) = cf(attribute);
            let mut value: CFTypeRef = std::ptr::null();
            let error = unsafe { AXUIElementCopyAttributeValue(self.0, attribute, &mut value) };
            (error == SUCCESS && !value.is_null()).then_some(Element(value))
        }

        fn set(&self, attribute: &str, value: &NSNumber) {
            let (_name, attribute) = cf(attribute);
            unsafe { AXUIElementSetAttributeValue(self.0, attribute, value as *const NSNumber as CFTypeRef) };
        }
    }

    impl Drop for Element {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }
}

/// When the process started, epoch ms (the kernel's BSD info of the process).
pub fn process_started_ms(pid: u32) -> Option<u64> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: the buffer is a proc_bsdinfo of the size passed; the call fills at most that.
    let got = unsafe { libc::proc_pidinfo(pid as libc::c_int, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (got == size).then(|| info.pbi_start_tvsec * 1_000 + info.pbi_start_tvusec / 1_000)
}

/// Ends a process (a background job the user chose to stop): asked to quit first, as `kill` does.
pub fn end_process(pid: u32) -> Result<()> {
    if pid == 0 || unsafe { libc::kill(pid as i32, libc::SIGTERM) } != 0 {
        return Err(format!("could not stop process {pid}: {}", std::io::Error::last_os_error()));
    }
    // One that ignores the request is ended outright a few seconds later, as Windows does at once.
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        if pid_alive(pid) {
            unsafe { libc::kill(pid as i32, libc::SIGKILL) };
        }
    });
    Ok(())
}

/// When the computer started, epoch ms (`kern.boottime`: "{ sec = 1700000000, usec = 0 } ...").
pub fn boot_ms() -> Option<u64> {
    let out = Command::new("sysctl").args(["-n", "kern.boottime"]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let sec: u64 = text.split("sec =").nth(1)?.split(',').next()?.trim().parse().ok()?;
    Some(sec * 1000)
}

/// Other running copies of this program (bridges agents started), by process id.
pub fn other_copies() -> Vec<u32> {
    let me = std::process::id();
    let out = Command::new("pgrep").args(["-x", "agentsignals"]).output().map(|o| o.stdout).unwrap_or_default();
    String::from_utf8_lossy(&out).lines().filter_map(|l| l.trim().parse().ok()).filter(|p| *p != me).collect()
}

/// The process that started `pid`.
pub fn parent_pid(pid: u32) -> Option<u32> {
    let out = Command::new("ps").args(["-o", "ppid=", "-p", &pid.to_string()]).output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok().filter(|p: &u32| *p > 1)
}

/// Asking after a process without starting one: this runs for every session twice a second.
/// Signal 0 only checks; a process of another user answers "not allowed", which means it is there.
pub fn pid_alive(pid: u32) -> bool {
    let pid = pid as i32;
    if pid <= 0 {
        return false;
    }
    if unsafe { libc::kill(pid, 0) } == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_typed_line_by_line() {
        let keys = prompt_keys("say \"ok\" \\\n\nда 🙂 ").unwrap();
        let typed: Vec<&str> = keys.lines().filter(|l| l.starts_with("do script")).collect();
        let line = |text: &str| format!("do script {text} & (character id 27) in it");
        assert_eq!(typed, [line(r#""say \"ok\" \\""#), line(r#""""#), line(r#""да 🙂 ""#)]);
        // What Claude Code would take for a paste goes the old way.
        assert!(prompt_keys(&"a".repeat(701)).is_none() && prompt_keys(&"я".repeat(501)).is_none());
        assert!(prompt_keys(&"я".repeat(500)).is_some() && prompt_keys(&"a\n".repeat(30)).is_none());
    }

    #[test]
    fn tells_a_suggestion_from_a_half_written_line() {
        // What stands before the cursor; Claude Code puts a no-break space after the sign.
        assert_eq!(after_sign("● Done 🙂\n────\n❯\u{a0}", 0), Some(true));
        assert_eq!(after_sign("────\n❯\u{a0}run the te", 0), Some(false));
        assert_eq!(after_sign("────\n❯\u{a0}да 🙂\n  ", 0), Some(false));
        assert_eq!(after_sign("────\n❯\u{a0}", 3), None);
    }

    #[test]
    fn the_window_goes_back_to_its_place() {
        let (screen, small, large) = ((0.0, 0.0, 1440.0), (380.0, 672.0), (1160.0, 869.0));
        // Room below and at the right: it stays.
        assert_eq!(place(None, (10.0, 875.0), small, large, screen).0, (10.0, 875.0));
        // None of either: left and up, and back.
        for home in [(530.0, 819.0), (1089.0, 700.0), (1300.0, 500.0)] {
            let (at, placed) = place(None, home, small, large, screen);
            assert_eq!(at, (280.0, 869.0));
            // The same size again, or another panel, changes nothing.
            let (at, placed) = place(placed, at, large, large, screen);
            assert_eq!(at, (280.0, 869.0));
            assert_eq!(place(placed, at, large, small, screen), (home, None));
            // Moved while it was open: it stays there.
            assert_eq!(place(placed, (100.0, 869.0), large, small, screen), ((100.0, 869.0), None));
        }
    }

    /// The live tests below drive the one Terminal this machine has: each opens windows and reads
    /// the whole tab list, so two of them at once see each other's tabs and one gives up on a tab
    /// the other is still using. Each holds this for its whole run, which makes them safe under the
    /// default thread pool. A test that panics leaves the lock poisoned without making the next one
    /// wrong, so the poison is taken back instead of failing the rest of the suite with it.
    fn one_terminal_at_a_time() -> std::sync::MutexGuard<'static, ()> {
        static TERMINAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
        TERMINAL.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[test]
    fn quoting() {
        // A folder or a session name with a quote stays one word of the command line.
        assert_eq!(sh_quote("/Users/me/it's work"), r#"'/Users/me/it'\''s work'"#);
        // And one piece of AppleScript text.
        assert_eq!(as_string(r#"say "hi" \ now"#), r#""say \"hi\" \\ now""#);
    }

    #[test]
    fn tab_listing_is_parsed() {
        // What the AppleScript hands back: 1-based positions, turned into the 0-based ones the
        // shared code counts in, titles kept whole.
        let text = format!("1{FIELD}52852{FIELD}2{FIELD}◑ api-server{FIELD}/dev/ttys003{RECORD}");
        let one: Vec<&str> = text.split(RECORD).filter(|r| !r.trim().is_empty()).collect();
        assert_eq!(one.len(), 1);
        let f: Vec<&str> = one[0].split(FIELD).collect();
        assert_eq!(f[3], "◑ api-server");
        assert!(tab_is(f[3], "api-server"));
    }

    #[test]
    fn this_process_is_alive_and_pid_zero_is_not() {
        assert!(pid_alive(std::process::id()));
        assert!(!pid_alive(0));
        // Nothing has this pid: the kernel's maximum is far below it.
        assert!(!pid_alive(900_000_000));
    }

    /// A script that never finishes is given up on instead of holding the worker thread, which
    /// would leave the session list empty. Takes PATIENCE seconds, so it is run by hand.
    #[test]
    fn editor_windows_on_this_platform() {
        assert!(editor_window_is("FiltersCamera (Workspace)", "/Users/me/Projects/FiltersCamera"));
        assert!(editor_window_is("MultiSelectionList.cs — Aromarket", "/Users/me/Dev/aromarket/"));
        assert!(editor_window_is("shop", "/Users/me/shop"));
        // The Windows shape keeps working: the app reads sessions of both.
        assert!(editor_window_is("lib.rs - DrawnUi.Rust - Visual Studio Code", r"c:\Dev\DrawnUi.Rust"));
        assert!(!editor_window_is("MultiSelectionList.cs — Aromarket", "/Users/me/Dev/aroma"));
        assert!(!editor_window_is("Aromarket", ""));
    }

    /// Live, by hand: it needs Accessibility for whatever runs the test (skipped without it). A
    /// folder no editor has open must come back as "no window", not as an error: that is the answer
    /// a click on a session whose window is closed gets.
    #[test]
    #[ignore]
    fn no_editor_window_has_that_folder() {
        let folder = std::env::temp_dir().join(format!("agentsignals-test-{}-editor", std::process::id()));
        // Without Accessibility for the test runner there is nothing to check: skipped, not failed.
        match focus_editor(&folder.to_string_lossy()) {
            Ok(found) => assert!(!found),
            Err(e) => eprintln!("skipped, Accessibility is not granted to the test runner: {e}"),
        }
    }

    #[test]
    #[ignore]
    fn a_script_that_hangs_is_given_up_on() {
        let _terminal = one_terminal_at_a_time();
        let began = std::time::Instant::now();
        let err = osascript("delay 600").expect_err("a script that never answers must fail");
        assert!(err.contains("did not answer"), "{err}");
        assert!(began.elapsed() >= PATIENCE && began.elapsed() < PATIENCE + std::time::Duration::from_secs(5), "{:?}", began.elapsed());
    }

    #[test]
    fn automation_refusal_is_named() {
        assert_eq!(
            script_error("34:42: execution error: Not authorized to send Apple events to Terminal. (-1743)"),
            "Terminal automation not allowed: System Settings > Privacy & Security > Automation"
        );
        assert_eq!(script_error("66:70: execution error: Terminal got an error: boom (-1728)"), "Terminal got an error: boom (-1728)");
    }

    /// A stand-in for claude that writes down how it was started, then stays alive like a session.
    #[cfg(test)]
    fn fake_claude(root: &Path, log: &Path) -> PathBuf {
        let bin = root.join("fake bin");
        std::fs::create_dir_all(&bin).unwrap();
        let fake = bin.join("claude");
        std::fs::write(
            &fake,
            format!("#!/bin/sh\necho \"ARGS=[$*] CWD=[$PWD] MARK=[${{CLAUDE_TEST_MARKER:-}}]\" >> {}\nsleep 600\n", sh_quote(&log.to_string_lossy())),
        )
        .unwrap();
        Command::new("chmod").arg("+x").arg(&fake).status().unwrap();
        fake
    }

    #[cfg(test)]
    fn wait_for_log(log: &Path) -> String {
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            let text = std::fs::read_to_string(log).unwrap_or_default();
            if !text.is_empty() {
                return text;
            }
        }
        String::new()
    }

    /// The tab that appeared since `before`, by the terminal device it was given.
    #[cfg(test)]
    fn new_tab(before: &[String]) -> Option<Tab> {
        tabs().unwrap().into_iter().find(|t| !t.tty.is_empty() && !before.contains(&t.tty))
    }

    /// Opens a real Terminal window with a stand-in for claude, then ends it the way Close session
    /// does and checks the tab is gone. Run by hand: `cargo test --release -- --ignored`.
    #[test]
    #[ignore]
    fn terminal_starts_and_closes_the_session() {
        let _terminal = one_terminal_at_a_time();
        let root = std::env::temp_dir().join(format!("agentsignals-test-{}-term", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (folder, log) = (root.join("my work's folder"), root.join("log.txt"));
        std::fs::create_dir_all(&folder).unwrap();
        let fake = fake_claude(&root, &log);
        // A marker of this process, which the new session must not inherit.
        unsafe { std::env::set_var("CLAUDE_TEST_MARKER", "inherited") };

        let name = format!("probe-{}", std::process::id());
        let before: Vec<String> = tabs().unwrap().into_iter().map(|t| t.tty).collect();
        let command: Vec<String> = [fake.to_string_lossy().into_owned(), "--resume".into(), "abc".into(), "-n".into(), name.clone()].to_vec();
        open_session(&folder.to_string_lossy(), &command, Some("agentsignals-test"), None).unwrap();

        let text = wait_for_log(&log);
        assert_eq!(text.lines().count(), 1, "one window started: {text}");
        assert!(text.contains(&format!("ARGS=[--resume abc -n {name}]")), "{text}");
        assert!(text.contains(&format!("CWD=[{}]", folder.display())), "the session's folder: {text}");
        assert!(text.contains("MARK=[]"), "CLAUDE variables must not reach the session: {text}");

        // Claude Code titles its tab "<marker> <name>"; the stand-in cannot, so it is titled here.
        let tab = new_tab(&before).expect("the new tab");
        let titled = format!("◑ {name}");
        osascript(&format!(
            "tell application \"Terminal\" to set custom title of tab {} of window id {} to {}",
            tab.tab + 1,
            tab.window_id,
            as_string(&titled)
        ))
        .unwrap();

        // Close session: the shell and the session in it end, and the tab goes away with them.
        let signals = Signals::new();
        assert!(signals.close_tab(&name).unwrap(), "the tab was found by its title");
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert!(new_tab(&before).is_none(), "the tab is gone");
        let left = Command::new("ps").args(["-t", tab.tty.trim_start_matches("/dev/"), "-o", "pid="]).output().unwrap();
        assert!(String::from_utf8_lossy(&left.stdout).trim().is_empty(), "nothing is left running in it");
        // A name nothing is titled after is not an error, just no tab.
        assert!(!signals.close_tab("no-such-session-here").unwrap());
        let _ = std::fs::remove_dir_all(root);
    }

    /// Reopens a closed session the way the window's Recent row does, with a stand-in for claude
    /// found on PATH. Run by hand with the test above.
    #[test]
    #[ignore]
    fn a_closed_session_reopens() {
        let _terminal = one_terminal_at_a_time();
        let root = std::env::temp_dir().join(format!("agentsignals-test-{}-reopen", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (folder, log) = (root.join("reopened here"), root.join("log.txt"));
        std::fs::create_dir_all(&folder).unwrap();
        let fake = fake_claude(&root, &log);
        // Claude Code is looked up on PATH: the stand-in goes first.
        let path = format!("{}:{}", fake.parent().unwrap().display(), std::env::var("PATH").unwrap_or_default());
        unsafe { std::env::set_var("PATH", path) };

        let before: Vec<String> = tabs().unwrap().into_iter().map(|t| t.tty).collect();
        let saved = crate::restore::Saved {
            id: "2f8c1d3e-0000-4444-8888-aaaaaaaaaaaa".into(),
            name: format!("reopened-{}", std::process::id()),
            cwd: folder.to_string_lossy().into_owned(),
            mode: "bypassPermissions".into(),
            ..Default::default()
        };
        crate::restore::reopen_one(saved.clone(), "", None).unwrap();

        let text = wait_for_log(&log);
        assert!(text.contains(&format!("--resume {}", saved.id)), "the conversation is resumed: {text}");
        assert!(text.contains("--permission-mode bypassPermissions"), "its permission mode comes back: {text}");
        assert!(text.contains(&format!("-n {}", saved.name)), "its name comes back: {text}");
        assert!(text.contains(&format!("CWD=[{}]", folder.display())), "in its own folder: {text}");

        // Leave no window behind.
        if let Some(tab) = new_tab(&before) {
            end_shell(&tab.tty).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(800));
            let _ = osascript(&format!(
                "tell application \"Terminal\"\n    if (count of tabs of window id {id}) is 1 then close window id {id} saving no\nend tell",
                id = tab.window_id
            ));
        }
        let _ = std::fs::remove_dir_all(root);
    }
}

/// Memory in use and CPU busy, in percent; CPU since the last call (`prev` keeps the counters).
/// Memory as Activity Monitor counts it: active, wired and compressed pages.
pub fn system_usage(prev: &mut Option<(u64, u64)>) -> Option<(f64, f64)> {
    #[repr(C)]
    #[derive(Default)]
    struct Vm64 {
        free: u32,
        active: u32,
        inactive: u32,
        wire: u32,
        zero_fill: u64,
        reactivations: u64,
        pageins: u64,
        pageouts: u64,
        faults: u64,
        cow_faults: u64,
        lookups: u64,
        hits: u64,
        purges: u64,
        purgeable: u32,
        speculative: u32,
        decompressions: u64,
        compressions: u64,
        swapins: u64,
        swapouts: u64,
        compressor: u32,
        throttled: u32,
        external: u32,
        internal: u32,
        total_uncompressed: u64,
    }
    unsafe extern "C" {
        fn mach_host_self() -> u32;
        fn host_statistics(host: u32, flavor: i32, info: *mut i32, count: *mut u32) -> i32;
        fn host_statistics64(host: u32, flavor: i32, info: *mut i32, count: *mut u32) -> i32;
    }
    let host = unsafe { mach_host_self() };
    // HOST_CPU_LOAD_INFO: user, system, idle, nice ticks.
    let mut ticks = [0u32; 4];
    let mut n = 4u32;
    if unsafe { host_statistics(host, 3, ticks.as_mut_ptr().cast(), &mut n) } != 0 {
        return None;
    }
    let idle = u64::from(ticks[2]);
    let total: u64 = ticks.iter().map(|t| u64::from(*t)).sum();
    let cpu = match prev.replace((idle, total)) {
        Some((i0, t0)) if total > t0 => 100.0 * (1.0 - idle.wrapping_sub(i0) as f64 / (total - t0) as f64),
        _ => 0.0,
    };
    // HOST_VM_INFO64.
    let mut vm = Vm64::default();
    let mut n = (std::mem::size_of::<Vm64>() / 4) as u32;
    if unsafe { host_statistics64(host, 4, (&mut vm as *mut Vm64).cast(), &mut n) } != 0 {
        return None;
    }
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as f64;
    let mut size = 0u64;
    let mut len = std::mem::size_of::<u64>();
    let name = c"hw.memsize";
    if unsafe { libc::sysctlbyname(name.as_ptr(), (&mut size as *mut u64).cast(), &mut len, std::ptr::null_mut(), 0) } != 0 || size == 0 {
        return None;
    }
    let used = f64::from(vm.active + vm.wire + vm.compressor) * page;
    Some(((100.0 * used / size as f64).clamp(0.0, 100.0), cpu.clamp(0.0, 100.0)))
}

/// Sets the app window's title; false when the window is not there yet.
pub fn set_title(title: &str) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    let title = title.to_string();
    on_main(move |mtm| {
        let found = own_window(mtm);
        if let Some(w) = &found {
            w.setTitle(&objc2_foundation::NSString::from_str(&title));
        }
        let _ = tx.send(found.is_some());
    });
    rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap_or(false)
}

/// Writes `lines` to a Claude Code session's inbox (a Unix socket; the path may carry "uds:").
pub fn post_to_inbox(socket: &str, lines: &str) -> Result<()> {
    use std::io::Write;
    let mut s = std::os::unix::net::UnixStream::connect(socket.trim_start_matches("uds:")).map_err(|e| e.to_string())?;
    s.write_all(lines.as_bytes()).map_err(|e| e.to_string())
}

/// Types the user's message into the Terminal.app tab `pid` runs in. In another terminal, or under
/// tmux, no tab has its tty: the message goes through the session's mailbox.
pub fn type_into(pid: u32, text: &str) -> Result<crate::typing::Typed> {
    let out = Command::new("/bin/ps").args(["-o", "tty=", "-p", &pid.to_string()]).output().map_err(|e| e.to_string())?;
    let tty = format!("/dev/{}", String::from_utf8_lossy(&out.stdout).trim());
    match tabs()?.into_iter().find(|t| t.busy && t.tty == tty) {
        Some(tab) => crate::typing::send(&mut TerminalTab { window: tab.window_id, tab: tab.tab + 1, tty, seen: String::new() }, text),
        None => Ok(crate::typing::Typed::NotNow),
    }
}

/// A tab of Terminal.app, typed into with `do script`, which neither raises the window nor touches the
/// clipboard, and always ends with Enter.
struct TerminalTab {
    window: i64,
    tab: u32,
    tty: String,
    /// The screen as it was read last: keys go only to that one.
    seen: String,
}

/// What Claude Code takes from one `do script` as typed: more is a paste to it (800 characters), and a
/// terminal hands over 1024 bytes at a time.
const LONGEST_LINE: (usize, usize) = (700, 1000);
const MOST_LINES: usize = 30;

/// The `do script` lines that put `text` into a prompt: an Escape before the Enter that `do script` adds
/// makes it Option+Enter, a new line. None: too long for that.
fn prompt_keys(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.len() > MOST_LINES || lines.iter().any(|l| l.chars().count() > LONGEST_LINE.0 || l.len() > LONGEST_LINE.1) {
        return None;
    }
    Some(lines.iter().map(|l| format!("do script {} & (character id 27) in it\ndelay 0.05\n", as_string(l))).collect())
}

/// Whether the cursor stands right after the prompt sign in the Terminal.app window with these bounds
/// and this text on its screen. AppleScript does not tell where the cursor is, Accessibility does. None
/// when not exactly one window is that one, or text is selected in it. Also None while the screen is
/// locked and for a window on another desktop (Space): Accessibility lists neither.
fn cursor_at_start(bounds: &[i64], seen: &str) -> Option<bool> {
    // `-a`: also when this runs inside Terminal.app.
    let out = Command::new("/usr/bin/pgrep").args(["-a", "-x", "Terminal"]).output().ok()?;
    let app = ax::Element::app(String::from_utf8_lossy(&out.stdout).trim().parse().ok()?);
    let size = seen.encode_utf16().count() as isize;
    let mut same = app.windows().into_iter().filter(|w| w.bounds().is_some_and(|b| b == bounds)).flat_map(|w| w.text_areas(6)).filter(|area| {
        // Its text ends with what the screen shows.
        area.length().and_then(|all| area.text((all - size).max(0), size.min(all))).is_some_and(|t| t.trim_end() == seen.trim_end())
    });
    let (Some(area), None) = (same.next(), same.next()) else { return None };
    let [at, selected] = area.selection()?;
    let from = (at - 2000).max(0);
    after_sign(&area.text(from, at - from)?, selected)
}

/// The same for the text before the cursor: only the prompt sign stands before it in its line.
fn after_sign(before: &str, selected: isize) -> Option<bool> {
    (selected == 0).then(|| before.rsplit('\n').next().is_some_and(|line| line.trim() == "❯"))
}

impl TerminalTab {
    /// Runs `what` in the tab, as long as it is still this session's.
    fn tell(&self, what: &str) -> Result<String> {
        osascript(&format!(
            "tell application \"Terminal\" to tell tab {} of window id {}\nif tty is not {} then error \"its tab is gone\"\n{what}\nend tell",
            self.tab,
            self.window,
            as_string(&self.tty)
        ))
    }

    /// Presses keys if the screen is still the one read last. Returns whether it was.
    fn press(&self, keys: &str) -> Result<bool> {
        let same = format!("if contents of it does not start with {} then return \"changed\"\n{keys}return \"pressed\"", as_string(&self.seen));
        Ok(self.tell(&same)? == "pressed")
    }
}

impl crate::typing::Terminal for TerminalTab {
    fn screen(&mut self) -> Result<(Vec<String>, Option<bool>)> {
        let all = self.tell(&format!(
            "set b to bounds of window id {} of application \"Terminal\"\nreturn (selected of it as text) & \" \" & (item 1 of b) & \" \" & (item 2 of b) & \" \" & (item 3 of b) & \" \" & (item 4 of b) & linefeed & (contents of it)",
            self.window
        ))?;
        let (head, seen) = all.split_once('\n').unwrap_or((&all, ""));
        self.seen = seen.to_string();
        // A tab behind another one is not in what Accessibility shows.
        let bounds: Vec<i64> = head.split(' ').filter_map(|n| n.parse().ok()).collect();
        let at_start = (head.starts_with("true ") && ax::allowed()).then(|| cursor_at_start(&bounds, seen)).flatten();
        Ok((seen.lines().map(String::from).collect(), at_start))
    }

    fn keys(&mut self, text: &str) -> Result<()> {
        self.write(text).map(|_| ())
    }

    /// A screen that changed since: not pressed, `send` looks again.
    fn enter(&mut self) -> Result<()> {
        self.press("do script \"\" in it\n").map(|_| ())
    }

    fn write(&mut self, text: &str) -> Result<bool> {
        prompt_keys(text).map_or(Ok(false), |keys| self.press(&keys))
    }
}

/// Nothing on macOS: Claude Code's own process does not carry its inbox there, only the processes it
/// starts do. The session's hooks and its Agent Signals tools report it.
pub fn process_env(_pid: u32, _names: &[&str]) -> Option<Vec<Option<String>>> {
    None
}

/// Brings the Claude (`claude`) or Codex desktop app to the front. False when it is not installed.
pub fn focus_app(claude: bool) -> Result<bool> {
    Ok(Command::new("open").args(["-a", if claude { "Claude" } else { "Codex" }]).status().map_err(|e| e.to_string())?.success())
}
