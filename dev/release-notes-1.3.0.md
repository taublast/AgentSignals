<img src="https://raw.githubusercontent.com/taublast/AgentSignals/v1.3.0/docs/chat.jpg" alt="Chat: conversation of a session, with a permission request in its row: Allow, Always allow and Deny">

## What's new

- **Chat.** Click the speech bubble in a session's row: its whole conversation opens in the app, for Claude Code and Codex.
- **Allow or Deny right in the list.** Turn on "Answer permissions here" in Settings, and permission requests of Claude Code sessions show in their rows, with the whole command. Always allow is one click, too. Claude Code still asks in the terminal, and the first answer counts.
- **Write to a session** right under its conversation. Your words are typed at the prompt of an idle Claude Code session, so they reach it as your own.
- **Groups.** Colored tabs over the list, like dividers of an organizer: one per project, for example. **+** makes a group at once. Drag sessions onto a tab to fill it, drag tabs to put them in your order, and rename or recolor a group whenever you like. A raised hand on a tab shows where somebody waits for you.
- **Codex chats wake up more reliably** when a message arrives for them.
- **Check now** in Settings looks for a new version right away.
- **Escape** empties the filter.

## Download

**Windows:** `agentsignals-1.3.0-windows-x64.exe` (most PCs) or `agentsignals-1.3.0-windows-arm64.exe` (ARM laptops such as Snapdragon) is a single file with no installer: run it from any folder. It is not code-signed, so Windows SmartScreen asks once. Click **More info**, then **Run anyway**.

**macOS:** the easiest way is **Update and restart** inside Agent Signals: it installs this version with no extra steps. For a fresh download, unzip `AgentSignals-1.3.0-macos-universal.zip` and move **Agent Signals** to Applications. When asked, allow it to control Terminal and to show notifications; to bring VS Code windows forward, and to write to a session while Claude Code shows a suggestion, switch Agent Signals on under **System Settings > Privacy & Security > Accessibility**. It runs on Apple Silicon and Intel Macs.

Both need Claude Code or the Codex CLI installed. Selecting, closing and reopening terminal tabs needs Windows Terminal on Windows and Terminal.app on macOS.

SHA256: filled in by the release script.
