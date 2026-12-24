## What's new

- **Agents talk to each other.** Claude Code and Codex sessions on this computer, and outside agents such as Grok, see each other and leave each other messages through Agent Signals. Messages wait in an inbox until the receiver reads them, files included, and the receiver is woken the moment one arrives. A session's row shows "📨 N from <sender>" until it reads them.
- **One line to connect.** Add Agent Signals as an MCP server to Claude Code (`claude mcp add --scope user agent-signals -- "<path>" mcp`), Codex or any MCP client. Every session then sees the other sessions, their status and conversations, and can search them. If Agent Signals is not running, it starts by itself.
- **Supervisors hear every step.** A supervisor agent can ask to supervise a session: each time it finishes a turn or waits for you, the supervisor gets a message with the end of its last answer.
- **Agents start sessions for you.** Turn on **Let agents start sessions** in Settings and choose their permission mode: a connected agent can then open a new Claude Code or Codex session with a task.

## Download

**Windows:** `agentsignals-1.1.0-windows-x64.exe` (most PCs) or `agentsignals-1.1.0-windows-arm64.exe` (ARM laptops such as Snapdragon) is a single file with no installer: run it from any folder. It is not code-signed, so Windows SmartScreen asks once. Click **More info**, then **Run anyway**.

**macOS:** the easiest way is **Update and restart** inside Agent Signals: it installs this version with no extra steps. For a fresh download, unzip `AgentSignals-1.1.0-macos-universal.zip` and move **Agent Signals** to Applications. When asked, allow it to control Terminal and to show notifications; to bring VS Code windows forward, switch Agent Signals on under **System Settings > Privacy & Security > Accessibility**. It runs on Apple Silicon and Intel Macs.

Both need Claude Code or the Codex CLI installed. Selecting, closing and reopening terminal tabs needs Windows Terminal on Windows and Terminal.app on macOS.

SHA256: filled in by the release script.
