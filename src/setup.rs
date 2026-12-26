//! Register the local stdio bridge using each client's own configuration commands.
//! No hooks, trust changes, credentials or app-server daemon needed.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub(crate) fn hidden(path: &Path) -> Command {
    let mut cmd = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.stdin(Stdio::null());
    cmd
}

pub(crate) fn run(cmd: &mut Command) -> Result<(bool, String), String> {
    use std::io::Read;
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    fn drain(stream: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stream.take(256 * 1024).read_to_end(&mut bytes);
            bytes
        })
    }
    let out = drain(child.stdout.take().unwrap());
    let err = drain(child.stderr.take().unwrap());
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            let bytes = if status.success() {
                out.join()
            } else {
                err.join()
            }
            .unwrap_or_default();
            return Ok((
                status.success(),
                String::from_utf8_lossy(&bytes).into_owned(),
            ));
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("command timed out".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

// Desktop includes a CLI even when its user never installed one on PATH.
pub(crate) fn codex_cli() -> Option<PathBuf> {
    if let Some(path) = crate::restore::codex().filter(|p| p.is_absolute()) {
        return Some(path);
    }
    #[cfg(windows)]
    {
        let shell = PathBuf::from(std::env::var_os("SystemRoot")?)
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let (ok, path) = run(hidden(&shell).args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-AppxPackage -Name OpenAI.Codex | Select-Object -First 1).InstallLocation",
        ]))
        .ok()?;
        let exe = PathBuf::from(path.trim()).join(r"app\resources\codex.exe");
        (ok && exe.is_absolute() && exe.is_file()).then_some(exe)
    }
    #[cfg(not(windows))]
    {
        [
            PathBuf::from("/Applications"),
            crate::platform::home_dir().join("Applications"),
        ]
        .into_iter()
        .map(|p| p.join("Codex.app/Contents/Resources/codex"))
        .find(|p| p.is_file())
    }
}

fn matches_bridge(codex: bool, text: &str, exe: &Path) -> bool {
    if codex {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
            return false;
        };
        v["enabled"] == true
            && v["transport"]["command"]
                .as_str()
                .is_some_and(|s| Path::new(s) == exe)
            && v["transport"]["args"] == serde_json::json!(["mcp"])
    } else {
        let field = |key: &str| {
            text.lines()
                .find_map(|l| l.trim().strip_prefix(key).map(str::trim))
        };
        field("Command:").is_some_and(|s| Path::new(s) == exe)
            && field("Args:") == Some("mcp")
            && field("Scope:").is_some_and(|s| s.starts_with("User"))
    }
}

fn register(
    codex: bool,
    cli: &Path,
    exe: &Path,
    dir: &Path,
    env: &[(&str, &Path)],
) -> Result<(), String> {
    let command = || {
        let mut cmd = hidden(cli);
        cmd.current_dir(dir).envs(env.iter().copied()).arg("mcp");
        cmd
    };
    let inspect = || -> Result<bool, String> {
        let mut cmd = command();
        cmd.args(["get", "agent-signals"]);
        if codex {
            cmd.arg("--json");
        }
        let (ok, answer) = run(&mut cmd)?;
        if ok {
            if matches_bridge(codex, &answer, exe) {
                return Ok(true);
            }
            return Err(
                "existing agent-signals registration differs or is disabled; left unchanged".into(),
            );
        }
        if answer.contains("No MCP server named") {
            return Ok(false);
        }
        Err("could not check MCP settings".into())
    };
    if inspect()? {
        return Ok(());
    }
    let mut add = command();
    add.arg("add");
    if !codex {
        add.args(["--scope", "user"]);
    }
    let (ok, _) = run(add.args(["agent-signals", "--"]).arg(exe).arg("mcp"))?;
    if !ok || !inspect()? {
        return Err("could not register agent-signals".into());
    }
    Ok(())
}

/// Agent Signals is already in the settings of Claude Code (~/.claude.json, user scope) or Codex
/// (~/.codex/config.toml): the Connect banner is not needed. A quick file read, no CLI run.
pub fn already_connected() -> bool {
    let home = crate::platform::home_dir();
    let claude = std::fs::read(home.join(".claude.json")).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).is_some_and(|v| v["mcpServers"].get("agent-signals").is_some());
    let codex = std::fs::read_to_string(crate::codex::home().join("config.toml")).is_ok_and(|t| t.lines().any(|l| l.trim() == "[mcp_servers.agent-signals]"));
    claude || codex
}

/// Returns true only when the Codex registration was verified.
pub fn connect() -> (bool, String) {
    let Some(exe) = crate::platform::command_exe() else {
        return (false, "Agent Signals command unavailable".into());
    };
    let dir = crate::platform::home_dir();
    let mut connected = false;
    let mut notes = Vec::new();
    for (name, codex, cli) in [
        ("Codex", true, codex_cli()),
        ("Claude Code", false, crate::restore::claude()),
    ] {
        let Some(cli) = cli.filter(|p| p.is_absolute()) else {
            notes.push(format!("{name} CLI not found."));
            continue;
        };
        match register(codex, &cli, &exe, &dir, &[]) {
            Ok(()) => {
                connected |= codex;
                notes.push(format!("{name} registered."));
            }
            Err(e) => notes.push(format!("{name} — {e}.")),
        }
    }
    notes.push("Restart open clients to load new tools.".into());
    (connected, notes.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_custom_registrations() {
        let exe = Path::new("My App/agentsignals");
        let config = |on| {
            serde_json::json!({"enabled":on,"transport":{"command":exe,"args":["mcp"]}}).to_string()
        };
        assert!(matches_bridge(true, &config(true), exe));
        assert!(!matches_bridge(true, &config(false), exe));
        assert!(!matches_bridge(true, &config(true), Path::new("other")));
        let output = "Scope: User config\n  Command: My App/agentsignals\n  Args: mcp";
        assert!(matches_bridge(false, output, exe));
        assert!(!matches_bridge(
            false,
            &output.replace("User", "Project"),
            exe
        ));
    }

    #[test]
    #[ignore = "requires local Codex and Claude Code CLIs"]
    fn isolated_registration() {
        let dir =
            std::env::temp_dir().join(format!("Agent Signals setup test {}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let exe = crate::platform::command_exe().unwrap();
        let env = [
            ("CODEX_HOME", dir.as_path()),
            ("CLAUDE_CONFIG_DIR", dir.as_path()),
        ];
        for (codex, cli, file) in [
            (true, codex_cli(), "config.toml"),
            (false, crate::restore::claude(), ".claude.json"),
        ] {
            let cli = cli.unwrap();
            for _ in 0..2 {
                register(codex, &cli, &exe, &dir, &env).unwrap();
            }
            let text = std::fs::read_to_string(dir.join(file)).unwrap();
            assert!(text.contains("agent-signals"));
            println!("{file}: registered and checked twice");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
