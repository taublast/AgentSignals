<img src="docs/banner.jpg" alt="Agent Signals for Claude Code and Codex: list of sessions with their status, and Agent map with live messages between agents">

**Agent Signals for Claude Code**: a small app for Windows and macOS that shows all your Claude
Code sessions in one window and tells you when one finishes or needs you.

If you have dozens of terminals open, each with a Claude Code agent at work, you know the problem:
which one is done, which one is waiting for your answer, and which one is still busy? Agent Signals
puts all of them in one small window and tells you when something happens, so you stop cycling
through tabs to find out.

- **See every session at a glance**: yellow is waiting for you, green is working, blue asked you something, red has just
  finished, gray is free.
- **Closed sessions come back**: closed a tab by mistake or rebooted? Each closed session stays in
  the list, and one click reopens it in its terminal, with its conversation, folder and permission
  mode. After a reboot, one click reopens them all.
- **Groups**: colored tabs over the list, one per project for example. Drag sessions onto a tab, drag tabs
  into your order; a raised hand on a tab shows where somebody waits for you.
- **Know when one finishes**: right-click a session and turn on what you want: a spoken
  "api-server finished", a sound, a notification, a flashing taskbar or Dock icon.
- **Jump to it**: click a session to bring its terminal tab to the front, or its VS Code window
  for a session in VS Code's Claude Code panel.
- **Codex too**: OpenAI Codex CLI sessions in Windows Terminal or Terminal.app get rows of their own,
  marked with a prompt badge (Claude Code sessions with an orange asterisk). Working, waiting for
  you and finished show the same way, with the same signals; a closed one reopens with `codex resume`.
- **Agents talk to each other**: one click on **Connect agents** adds Agent Signals as a tool to
  Claude Code and Codex. Sessions then see each other and leave each other messages, files included;
  an idle session wakes up when a message arrives, also a Codex app chat or a minimized window. Reopen
  sessions that were open before you connected, so they join in. A
  supervisor agent can follow a session and hears each time it finishes or waits for you.
- **Grok and other agents too**: any agent that can use MCP tools can join. It gets a mailbox of its own,
  exchanges messages with your sessions and shows up on Agent map.
- **My prompts**: your last message to every session with the answer to it, newest first, however much was
  said after that. Click one to open the chat at your message.
- **Chat**: a session's whole conversation in the app. Read it, answer it, and choose Allow or Deny when
  Claude Code asks for permission, without looking for its terminal.
- **Agent map**: a live picture of who sends messages to whom. Click an agent to see its messages, its
  last answer and its attachments, and write to it from there.
- **Pin to top**: pinned sessions stay at the top of the list, whatever their status.
- **Full accessibility**: use it with the keyboard (Tab and the arrow keys) and with screen
  readers. Every session reads its name, its status and what a click does; menus read which
  signals are on.
- **Updates itself**: when a newer release is out, **Update and restart** downloads it, puts it in
  place of the app and reopens it, with your settings kept; Later hides it until the next one. The
  version you run is at the bottom of the list.
- **In your language**: English, Deutsch, Español, Français, Italiano, Português, Srpski and
  Русский, or the system's language. Dark, light or system theme.

Watching sessions needs nothing in Claude Code or Codex: the app reads what they already keep.
Messages between agents need **Connect agents**, once.
Windows and macOS, written in Rust, its UI drawn with [DrawnUi.Rust](https://github.com/DrawnUi/DrawnUi.Rust).

<img src="docs/sessions.jpg" alt="Agent Signals: filter field with Agent map, Settings and Help, a pinned session, sessions waiting (yellow), working (green), asking a question (blue), just finished (red) and idle (gray) with their signal icons, two rows tinted, and status bar with counts" width="400">

## The window

**Top bar**: a field that filters the sessions by name, title, remote id or note, and the
**Agent map**, **Settings** and **Help** buttons.

**Status bar**: how many sessions are waiting for you, are working, asked you something, idle and
closed. While signals are muted it shows **Muted**; a click turns them back on.

**Agent map** opens at the right of the list; the window grows for it and gets its size back when it
closes. Agents are cards, arrows show who wrote to whom and how often, dashes move along an arrow for
two minutes after a message. A card's frame has the color of the agent's status.

<img src="docs/agent.jpg" alt="Agent map in Pond look: one agent in the middle with everybody it talks to, below its attachments, a field to write to it, its last answer and its messages">

- **Double-click a row** of the list: the map opens with that session in the middle.
- **Click an agent**: it moves to the middle with everybody it talks to. Below: its attachments, a field to
  write to it, its last answer and its messages. A click on a message opens it whole.
- **Right-click an agent** for the same menu its row in the list has.
- **Attachments**: images, videos, sounds and files of the session, and artifacts it published, shown
  inside the app. Filter them by kind, order them by type or newest first; right-click one to open it in its
  app, show it in its folder or copy it.
- **Period**: last hour, 24 hours or 7 days. **Visual**: Classic, Space, Pond, Nature or Circuit.

<img src="docs/looks.jpg" alt="Agent map in its five looks: Classic, Space, Pond, Nature and Circuit">

**Chat** opens at the right of the list, too: click the speech bubble in a session's row.

<img src="docs/chat.jpg" alt="Chat in Agent Signals: conversation of a session at the right of the list, with a permission request in its row: Allow, Always allow and Deny">

- **Whole conversation**, for Claude Code and Codex sessions: what you wrote, the answers, messages from
  other agents. Work in between is one line, such as "Commands run: 2 · files changed: 1"; a click opens it.
- **Write to the session** in the field below and press Enter. Your words are typed at the empty
  prompt of an idle Claude Code session, so they reach it as your own. A line you left half-written there stays
  as it is, and a working session gets your message when its turn ends. On macOS this works in Terminal.app;
  there a message with a line over 700 characters (500 in Cyrillic) or more than 30 lines goes through the
  session's inbox. So does a message while Claude Code shows a suggestion in the prompt, unless Agent
  Signals has the [Accessibility permission](#macos) and the window is on the desktop you see: only then
  it can tell a suggestion from a line you wrote.
- **Allow, Always allow, Deny**: with **Answer permissions here** on in Settings, a permission request of a
  Claude Code session in a terminal shows in its row in the list, with the whole command, and in its chat. Claude Code asks in the
  terminal as well, and the first answer counts. **Always allow** is there when Claude Code offers
  a rule, and you see what the rule covers. Only your click in the app answers: agents cannot answer for you. Codex
  asks in its own window.

**My prompts** shows your own last messages instead of the sessions: click the button with a person, the first
one over the list.

<img src="docs/prompts.jpg" alt="My prompts in Agent Signals: last message to each session with its answer, newest first, and a chat opened at that message">

- **The answer** is what the agent said when it was done with your message. What it said after that is folded
  below it: click **later messages** to read it there.
- **New answer** marks the ones you have not opened yet. The line at the bottom counts them, the messages still
  without an answer, and the sessions that need you.
- **Click a card** to open the chat at your message. Groups and the filter work as in the list.

**Settings**

- **Appearance**: theme (System, Dark, Light) and language (System or one of the eight).
- **Signals**: **Mute all signals** silences every signal, for example during a call. Status
  changes are still listed under Recent.
- **Sessions**: **Detect questions** turns the blue "asked you something" status on or off; the
  folder that sessions started in your home folder reopen in.
- **App**: **Keep window on top**, **Start with Windows** (on macOS **Open at login**), **Check for
  updates** and **Check now**.

**Help** explains the colors, the clicks and the keys, and ends with the version and links to the
repository and its issues.

**After a reboot** the list starts with "Sessions from last time that are closed: 20" and their names.
**Reopen sessions from last time (20)** reopens each one with `claude --resume`: its conversation,
its start folder, its permission mode and its name, a few seconds apart. On Windows they come back
in Windows Terminal, grouped into windows and tabs as they were; on macOS each in a Terminal window
of its own. **Not now** hides the offer; they stay in the list as closed sessions. A reopened session waits for you;
it does not continue interrupted work by itself.

### Sessions started in your home folder

Claude Code never saves trust for the home folder, so a session started there asks "trust this
folder?" every time it opens, also when it is reopened. Start agents in a folder of their own
instead, for example `%USERPROFILE%\Agents` (Windows) or `~/Agents` (macOS); it asks once and
stays trusted. To keep the memory your agents built in the home folder, give that folder a
`.claude/settings.local.json` with

```json
{ "autoMemoryDirectory": "~/.claude/projects/C--Users-<you>/memory" }
```

(on macOS `-Users-<you>` in place of `C--Users-<you>`)

(the memory folder of your home folder; Claude Code reads this setting only from local or user
settings). Conversations started in the home folder resume from the new folder without trouble.
To have Agent Signals reopen them there too, set `"reopen_home_in"` to that folder in the app's
`sessions.json` while the app is closed (`"C:\\Users\\<you>\\Agents"` in
`%APPDATA%\AgentSignals\sessions.json` on Windows, `"/Users/<you>/Agents"` in
`~/Library/Application Support/AgentSignals/sessions.json` on macOS).

**One row per Claude Code session**; the rows of sessions that need a look (waiting, asking, working,
finished unseen) are a little brighter than idle and closed ones. In this order: waiting for you first, then
working, then the ones that asked you something, then idle, then closed; in each group the newest
on top (the question asked last, the session that finished or closed last).

- **Click** a row: its terminal tab comes to the front. Click a closed (gray) row and it opens
  again in the terminal, with its conversation. A row with a **VSC** chip is a session in VS Code's
  Claude Code panel: a click brings that VS Code window to the front.
- **Right-click** a row (or the Menu key):
  - **📋 Copy name**: the session's name, to paste into a message to it or to another agent.
  - **Chat**: the session's conversation at the right of the list.
  - **📨 Send a message**: a field to write to it.
  - **💬 Answers**: every question you asked in the session with the start of Claude's answer,
    newest first, and a search over both. Click one to read the whole answer, select or copy it, or go
    to the session; right-click one to open, pin, unpin or copy it straight from the list. For the important answer that got buried under pages of later talk: **Pin** it and
    it stays first in the list, kept with its text even when the conversation is gone.
  - **📎 Attachments**: its pictures, videos, sounds, files and artifacts.
  - **🔊 Announce when finished**: the app says "<name> finished" every time it finishes.
  - **🔔 Play a sound when finished**: a short sound (tada on Windows, Glass on macOS).
  - **💬 Notify when finished**: a notification "<name> finished". Click it and the session's
    terminal tab comes to the front, as with a click on its row.
  - **⚡ Flash taskbar when finished**: on Windows the session's terminal window flashes on the
    taskbar until you switch to it (taskbar buttons are usually grouped, so the Windows Terminal
    button flashes: hover it to see which window). On macOS Agent Signals' own Dock icon bounces.
  - **🔐 Permission mode**: Manual, Accept edits, Plan, Auto or Bypass permissions. A running
    session restarts in its tab in that mode (a reply in progress stops); a closed one reopens in it.
    Sessions reopen in the mode they last ran in anyway.
  - **🗂 Move to group**: puts the session in a group (see Groups), an existing or a new one.
  - **🎨 Tint**: opens a palette next to the menu; the color you pick tints the session's row (None
    takes it off). Tints are kept by session name, so a reopened session or a new one with the same
    name gets it back.
  - **❌ Close session**: closes its terminal tab after you confirm. Claude ends there; the session
    stays in the list, gray, and a click reopens it. Sessions in VS Code are closed in VS Code.

  Each signal item turns into "Stop ..." once it is on; choose it again to turn it off.

  On a closed session the menu has **📋 Copy name**, **💬 Answers**, **🔄 Reopen**, **🔐 Permission mode**, **🗂 Move to group**, **🎨 Tint** and **🗑 Remove** (takes it off the list;
  the conversation itself stays, `claude --resume` still finds it).

  Codex sessions have the same menu without Answers and Permission mode.

<img src="docs/groups.jpg" alt="Groups in Agent Signals: colored tabs over the list, a session being dragged onto another tab" width="400">

**Groups** are colored tabs over the list, one per project for example. Every session starts in
**General**, which is always there. **+** makes a group at once, with a name (Group1, Group2...) and a
color of its own. Drag a session onto a tab to put it in that group (onto **+** for a new one), or use
**Move to group** in its menu. Drag a tab to another place to reorder the groups, or press Shift and an
arrow key on it. Double-click a tab to rename it, right-click it to rename it, pick another color or
delete it: its sessions go back to General. A raised hand on a tab says that somebody in that group waits
for you. The filter searches all groups. Groups are kept by session name, as tints are, and a renamed
session stays in its group.

**Closed sessions** stay in the list when you close their terminal, until you remove them. Only
sessions that run in a terminal are kept, and only once they have a conversation (a session closed
before its first message has nothing to reopen).

**Just finished**: a session that finishes gets a red dot, so you see what is new. It turns gray when
you click the row (or its notification), or the session starts working again.

**Asked you something**: a session whose last answer ends with a question turns blue, with that
question on its row, also when Claude Code itself calls it idle. Yellow stays for what Claude Code
itself waits on: a permission dialog or an input prompt. A session whose turn is over is
finished, also while a server or another background command it started keeps running.

**Recent**: the last status changes ("frontend finished after 17m") and which signals they gave.

The list scrolls when it is longer than the window; the bar on the right shows where you are.
Rows, menu items and the switches light up under the mouse.

### What the colors and icons mean

| On a row | Meaning |
|---|---|
| 🟡 yellow dot | Claude Code waits for you: a permission dialog, an input prompt. |
| 🟢 green dot | The session is working. |
| 🔵 blue dot | The last answer asked you something; the question is on the row. |
| 🔴 red dot | It just finished and you have not clicked it yet: new for you. |
| ⚪ gray dot | The session is idle: it finished and has nothing to do. |
| ⚪ gray dot, gray name, "closed 2h" | The session is closed: its terminal is gone. Click to reopen it. |
| **VSC** chip | The session runs in VS Code's Claude Code panel, not in a terminal. |
| orange asterisk before the name | A Claude Code session. |
| prompt badge before the name | An OpenAI Codex CLI session. |
| ✋ 1m | Waiting for you, for 1 minute so far. |
| speech bubble with "?", 5m | Asked you something 5 minutes ago. |
| ⚙ 4m | Working, for 4 minutes so far. |
| 18m (no icon) | Idle, finished 18 minutes ago. |
| 🔊 after the name | You will hear "<name> finished". |
| 🔔 after the name | You will hear a sound when it finishes. |
| 💬 after the name | You will get a notification when it finishes. |
| ⚡ after the name | Its terminal flashes on the taskbar (Agent Signals bounces in the Dock on macOS) when it finishes. |
| Line under the name | What it waits for ("input needed"), a status line an agent posted there (see API), or its project folder. |

| In the menu | Meaning |
|---|---|
| 🔇 Stop announcing | Announcing is on for this session; choose it to turn it off. |
| 🔕 Stop the sound | The sound is on; choose it to turn it off. |
| 💬 Stop notifying | Notifications are on; choose it to turn them off. |
| ⚡ Stop flashing | Flashing is on; choose it to turn it off. |

## Under the hood

- **Sessions** come from Claude Code's own registry, `~/.claude/sessions/<pid>.json` (name, `busy`
  / `idle` / `waiting`). No hooks, nothing to configure in Claude Code.
- **Asked you something** (`question`, blue) is the app's own status, detected from the end of each
  session's conversation file (`~/.claude/projects/...`): Claude ended its turn, and its last
  paragraph (or the one before a list of options or sources) has a line ending with a question
  mark, or the answer has an "Open questions:" section. A turn that is over counts as finished even
  while a background command still runs. The file is read again only when it changed.
- **Codex sessions** come from the terminal tab titles Codex sets (`<thread name> | <project>`, a
  spinner while it works, `Action Required` while it waits), matched to the thread names in
  `~/.codex/session_index.jsonl` (`CODEX_HOME` when set). Whether a turn runs comes from the thread's
  file under `~/.codex/sessions/`. The titles are read every second while a Codex session works,
  every 5 seconds otherwise. A thread shows once Codex has named it, after its first message.
- **Events**: `started`, `finished` (busy to idle, or to asked), `waiting` (needs input, dialog open), `closed`.
- **Rules** say which event of which session gives which signal. The menu's signal items make them;
  they persist in the app's folder: `%APPDATA%\AgentSignals` on Windows,
  `~/Library/Application Support/AgentSignals` on macOS.
- `agentsignals demo` opens the app with invented agents, `agentsignals --version` says the version.
- **Optional, for agents**: a local API (below) lets Claude agents add rules (also for `waiting`,
  `started`, `closed`), signal right away, or post a status line under a session.

Windows 10 or 11 with Claude Code installed (any installer: native or npm). Selecting, closing and
reopening terminal tabs needs Windows Terminal; the list and the signals work with any terminal.
On macOS the same, with Terminal.app in that part: see [macOS](#macos) for its folders and the two
permissions it asks for.

## Download

[Releases](https://github.com/taublast/AgentSignals/releases) have both downloads. Prefer to build
it yourself? Read on.

**Windows**: `agentsignals-<version>-windows-x64.exe` (most PCs) or `-windows-arm64.exe` (ARM
laptops such as Snapdragon), one file, no installer, run it from any folder. It is not
code-signed, so Windows SmartScreen asks once: **More info**, then **Run anyway**.

**Mac**: `AgentSignals-<version>-macos-universal.zip`, one build for Apple silicon and Intel. Unzip
it and move **Agent Signals.app** to Applications. It is signed and notarized, so it opens with no
warning; the first time it needs something, macOS asks for notifications and for permission to
control Terminal (see [macOS](#macos)).

## Build and run

On Windows as below; on macOS see [macOS](#macos).

1. Check the tools:
   ```powershell
   rustc --version     # 1.85 or newer (built with 1.94)
   ```
   Missing? Install Rust and the Microsoft C++ build tools it links with:
   ```powershell
   winget install Rustlang.Rustup
   winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --quiet --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
   ```
2. Build and start it from the repository folder:
   ```powershell
   cargo build --release
   Start-Process .\target\release\agentsignals.exe
   ```
   The first build takes a few minutes: it downloads Skia prebuilt for the drawnui crate. Later
   builds take seconds. Starting it a second time flashes the running one instead.
3. For the release files: `dev\release.ps1` builds `target\dist\agentsignals-<version>-windows-x64.exe`
   and `-arm64.exe` with local folder paths remapped out of the binary, and fails if any is left.
   ARM64 is cross-built and needs Visual Studio's "MSVC ARM64 build tools"
   (`dev\release.ps1 -Arch x64` builds x64 only).
4. To check a build the way a new machine meets it, with the app closed: `dev\machine-test.ps1`
   (or `dev\machine-test.ps1 target\dist\agentsignals-<version>-windows-x64.exe`). It starts the app on a fresh
   empty profile, starts it twice, starts it while another program holds its port (an error
   message must show), then runs the unit tests and a live Windows Terminal test that opens one tab
   and closes it.

### Code layout

Everything that differs per operating system is in `src/platform/`, one file per system
(`windows.rs`, `macos.rs`); `src/platform/mod.rs` lists what each one provides. The window, the session
list, rules, signals logic, the API and the session memory are shared and never call the system
directly.

The texts are written in English in the code (`tr("...")`); `i18n/<language>.json` maps each one to
its translation, and a text a language lacks shows in English.

### Start with Windows

Settings > App > **Start with Windows** (on macOS **Open at login**): the app then starts when you
sign in, so after a reboot it offers your sessions from last time right away.

## macOS

Claude Code installed (native installer or Homebrew) and Terminal.app. The session list and the
signals work with any terminal; selecting, closing and reopening tabs is Terminal.app only.

Build and run it from the repository folder:

```sh
cargo build --release
./target/release/agentsignals
```

Run this way it is a bare program, not an app: macOS shows its notifications under the system's
script tool, and a click on one only dismisses it. The download, a real app, does both properly.
`dev/release.sh` builds that app: universal (Apple silicon and Intel), signed and notarized when
Xcode is signed in to an Apple developer account, ad-hoc signed for local use otherwise.

The first launch of the download asks macOS for permission to open it; the app's window appears
once that is answered. Three more permissions are asked for the first time they are needed, all
under **System Settings > Privacy & Security**:

- **Automation > Terminal** — for clicking a row (focus its tab), Close session, and reopening a
  session. Refused, those say so under Recent instead of failing quietly; the list and every signal
  keep working. You can grant it later.
- **Accessibility** — for clicking a VS Code session's row, to bring its window to the front.
  VS Code is not scriptable and no other permission can both find the window with that folder open
  and raise it. Asked for the first time such a row is clicked; refused, the row says so under
  Recent and nothing else changes. The same permission lets a message from a chat be typed while
  Claude Code shows a suggestion in the prompt: Agent Signals then reads where the cursor stands in
  that Terminal.app window. It never asks for the permission for that; switch it on in System
  Settings if you want it.
- **Notifications** — for the notification signal; they show under Agent Signals' name.

What differs from Windows:

- **Sounds** come from `/System/Library/Sounds` and `~/Library/Sounds` (`.aiff`, `.wav`); the
  finished sound is `Glass`. Sounds and speech share one queue, so two signals at once are heard
  one after the other, as they are on Windows.
- **Flash** always bounces Agent Signals' own Dock icon, never the terminal's: one application
  cannot make another's icon jump. Recent says `flash app` for it.
- **Reopening a session** opens a Terminal **window** of its own, not a tab beside the others:
  putting a tab in a chosen window needs keystroke injection (Accessibility permission), and aimed
  at the wrong window it would open a tab in one of yours.
- **Close session** ends the session's shell, which ends Claude Code in it, and then closes its
  window. Terminal.app's scripting cannot close a single tab, so a session sharing a window with
  other tabs leaves its tab behind, emptied.
- Files live in `~/Library/Application Support/AgentSignals`, and the sessions are read from
  `~/.claude/sessions/<pid>.json`.

## Set up with Claude

Your Claude Code agent can build and start the app for you. Tell it:

```
Set up Agent Signals from https://github.com/taublast/AgentSignals: clone it, follow the README's
Build and run section, start the app, then install skill/agent-signals as my personal skill.
```

It installs the skill by copying `skill/agent-signals` to `~/.claude/skills/agent-signals`
and writing the clone's folder in place of `<app-folder>` in its `SKILL.md`. The skill is optional:
it lets agents use the API, for example to add a rule when you ask "tell me when any agent needs me".

## API

Optional, for Claude agents and scripts: `http://127.0.0.1:47801`; `GET /` prints this list.

| Call | Body | |
|---|---|---|
| `GET /sessions` | | live sessions: name, pid, status, waiting_for, title, since_ms, cwd, note |
| `GET /rules` | | rules |
| `POST /rules` | `{session, on, sound?, say?, toast?, title?, flash?, raise?, once?, min_busy_s?}` | `session` a name or `*`; `on` finished, waiting, started, closed |
| `DELETE /rules/<id>` | | |
| `POST /signal` | `{sound?, say?, toast?, title?, flash?, raise?, session?}` | signal now |
| `POST /note` | `{session, text}` | a line under the session (empty clears) |
| `GET /tints` | | session rows' tint colors |
| `POST /tint` | `{session, color}` | tint the session's row, `color` as `#RRGGBB` (empty clears) |
| `POST /focus` | `{session}` | select its terminal tab (a VS Code session: its VS Code window) |
| `GET /events` | | last 50 events and what fired |
| `GET /sounds` | | playable sound names |
| `GET /version` | | this app's version |
| `POST /quit` | | closes the app (a newer version started while this one runs takes over) |

`flash` flashes the session's terminal window (Agent Signals itself when there is no session, the
session is in a terminal the app does not control, or on macOS); `raise` brings Agent Signals
forward. Text fields take `{name}` and `{waiting}`. Sounds: a name from `GET /sounds` (the app's
`sounds` folder, then the system sounds: `C:\Windows\Media` on Windows, `/System/Library/Sounds`
on macOS) or a full path to a sound file. Sounds and speech share one queue, so signals never
overlap.

```powershell
$r = @{ session = "api-server"; on = "finished"; sound = "tada"; say = "{name} finished" } | ConvertTo-Json
Invoke-RestMethod -Method Post http://127.0.0.1:47801/rules -Body $r -ContentType application/json
```

```sh
curl -s http://127.0.0.1:47801/rules -d '{"session":"api-server","on":"finished","sound":"Glass","say":"{name} finished"}'
```

Localhost only, no authentication: any local process can make it beep.

## Notes

- The session file format is Claude Code's internal one (seen on 2.1.287 to 2.1.309); missing fields are tolerated.
- A session with no name of its own (`dev-3f`) shows its custom or AI title in the terminal tab; the app
  reads that title from the transcript tail to find the tab.
- Windows: a notification needs the per-user AUMID `AgentSignals`, registered on start under
  `HKCU\Software\Classes\AppUserModelId\AgentSignals`.
- A session that cannot be reopened (Claude Code or the terminal not found) shows under Recent
  as "not reopened" with the reason. A start folder that no longer exists reopens in your home
  folder (or `reopen_home_in`).
- API `raise` on Windows: Windows may refuse to bring a window forward from the background; the
  taskbar button flashes instead.

## What it reads and writes

- Reads `~/.claude/sessions/*.json` (Claude Code's list of live sessions) and, from
  each session's transcript, its first lines (start folder), its last lines (permission mode) and,
  for a session without a name of its own, its title. The Agent map also reads the messages
  sessions sent each other there, and the attachments of the agent you click; the chat reads the conversation of its session.
- Writes `rules.json`, `settings.json` (row tints, groups, theme, language, the look of the map, the Settings switches, the version you chose Later for), `pins.json` (pinned answers, with their text), `sessions.json` (the terminal sessions; closed ones stay until you remove
  them) and, after a crash, `crash.log` in its folder (`%APPDATA%\AgentSignals` on Windows,
  `~/Library/Application Support/AgentSignals` on macOS). On Windows it registers the notification
  AUMID under `HKCU\Software\Classes\AppUserModelId\AgentSignals`.
- With **Connect agents**: adds an `agent-signals` MCP server to `~/.claude.json` and to Codex's
  `config.toml`. The **Hand sessions their messages** switches add hooks to `~/.claude/settings.json`
  and to Codex's `hooks.json`; turning them off removes them. Messages wait in `mailbox` in its folder
  until read. **Answer permissions here** adds a `PermissionRequest` hook to
  `~/.claude/settings.json`; turning it off removes it. To wake an idle Codex chat it runs `codex queue`.
- Types what you write in a chat into that session's terminal, when its prompt is empty (on macOS in
  Terminal.app, without bringing its window to the front). It types
  only your own messages; messages of agents go through their inbox.
- Starts a terminal only when you reopen sessions: `wt` on Windows, Terminal.app on macOS.
- Asks GitHub for the latest release at start, once a day and when you choose Check now (`api.github.com`, through the
  system's `curl`), and downloads it from GitHub when you choose Update and restart: GitHub sees
  those requests and your IP address, nothing else is sent.
- The API listens on 127.0.0.1 only.

## License

MIT, see [LICENSE](LICENSE). Open Sans (`assets/OpenSans-Light.ttf`, `assets/OpenSans-Regular.ttf`, `assets/OpenSans-Semibold.ttf`) is under the Apache License 2.0,
see [assets/OpenSans-LICENSE.txt](assets/OpenSans-LICENSE.txt).
