---
name: agent-signals
description: Use the Agent Signals desktop app to watch Claude Code and Codex sessions on this machine and signal the user (sound, spoken text, notification, taskbar or Dock flash, focus a terminal tab). Trigger on "agent signals", "signals app", "play a sound when <agent> finishes", "say it out loud when", "notify me when", "tell me when <session> is done / needs input", "which agents are busy", "show a status for", "track the agents".
---

# Agent Signals

Windows and macOS app in `<app-folder>` with a local HTTP API on `http://127.0.0.1:47801`. It lists every
live Claude Code session on this machine (it reads `~/.claude/sessions` itself) and runs signals.
`GET /` prints the API.

## Codex sessions

Use `list_sessions` to find Codex threads by ID. Look for `place` values `codex-app`, `vscode` or
`terminal`. Desktop and editor discovery requires held writer locks under `$CODEX_HOME/thread-writer-locks`.
An old conversation in history alone does not count as open. Codex PID values are synthetic row
identifiers. Never use them for process commands. Clicking Desktop rows brings Codex forward
without selecting a specific thread.

For Codex, `connected` means Agent Signals observed that thread make an MCP call through a
still-running bridge. After Agent Signals restarts, this stays false until another call. Send
messages by `session_id` even when it is false. Use `read_inbox` with your own thread ID.

Choose **Connect agents** on first run or in **Settings → Agents**. Agent Signals registers
its MCP command with detected Claude Code and Codex clients. Restart open clients to load new tools.
Existing custom registrations stay unchanged. Manual setup commands below remain available.

**Wake idle Codex sessions** uses `codex queue` to notify an existing thread. It requires
a Codex version with queue support. No hooks or daemon setup required. Send to `session_id`,
not an outside mailbox with the same name. Agent Signals waits for busy threads to finish,
then queues 1 inbox check per unread batch. Message contents stay in Agent Signals.
On notification, call `read_inbox` with your own ID. A queued message remains unread
until retrieved. Check recipient status and unread count before sending another page.

Optional **Hand Codex sessions their messages** installs hooks for start, prompt submission
and turn end. Review those commands in Codex CLI with `/hooks` only if using this option.

## Start it when it is not running

Windows:

```powershell
try { Invoke-RestMethod http://127.0.0.1:47801/sessions | Out-Null } catch {
    Start-Process "<app-folder>\target\release\agentsignals.exe"
    Start-Sleep 2
}
```

macOS (the downloaded app in Applications, or the build in `<app-folder>`):

```sh
curl -s -o /dev/null http://127.0.0.1:47801/sessions || open -a "Agent Signals" || ("<app-folder>/target/release/agentsignals" &)
```

Not built yet: run `cargo build --release` in `<app-folder>` (see its README).

## Turn the user's request into a rule

The app watches the sessions itself; a rule fires even when no agent is around. Do not poll the
sessions yourself to fire signals: add a rule.

| The user says | Rule |
|---|---|
| "every time api-server finishes, play a sound" | `{session:"api-server", on:"finished", sound:"tada"}` (macOS: `"Glass"`; names from `GET /sounds`) |
| "say it out loud when build-bot finishes" | `{session:"build-bot", on:"finished", say:"{name} finished"}` |
| "tell me when build-bot is done" (one time) | `{session:"build-bot", on:"finished", say:"{name} finished", toast:"{name} finished", once:true}` |
| "warn me when any agent needs me" | `{session:"*", on:"waiting", say:"{name} needs you", flash:true}` |
| "ignore quick answers" | add `min_busy_s: 30` to a `finished` rule |

- `on`: `finished` (busy to idle), `waiting` (asks for input or has a dialog open), `started`, `closed`.
- `session`: the exact name from `GET /sessions` (case does not matter), or `*`. Check the name
  there first.
- Actions, any mix: `sound` (a name from `GET /sounds`, or a full path to a sound file), `say` (spoken),
  `toast` (+ optional `title`), `flash`, `raise`. Text takes `{name}` and `{waiting}`.
- Rules persist across restarts. List with `GET /rules`, remove with `DELETE /rules/<id>`.
  Tell the user which rule you added (its id) and how it will sound.

```powershell
$r = @{ session = "api-server"; on = "finished"; sound = "tada"; say = "{name} finished" } | ConvertTo-Json
Invoke-RestMethod -Method Post http://127.0.0.1:47801/rules -Body $r -ContentType application/json
```

```sh
curl -s http://127.0.0.1:47801/rules -d '{"session":"api-server","on":"finished","sound":"Glass","say":"{name} finished"}'
```

## Other calls

- Signal now: `POST /signal {say:"build done", sound:"chimes", session:"<your name>"}`.
- A status line under a session: `POST /note {session:"<name>", text:"packing 3 of 7"}`; empty
  `text` clears it.
- `POST /focus {session}` selects that session's terminal tab (Windows Terminal, or Terminal.app on macOS). Only when the user asks: it
  changes what they are looking at.
- Tint a session's row: `POST /tint {session:"<name>", color:"#3B82F6"}`; empty `color` clears it,
  `GET /tints` lists them. Only when the user asks.
- `GET /events`: the last 50 status changes and what fired. Read it to check a rule worked.

## Talking to other agents (MCP)

Agents of any kind (Claude Code, Codex, Grok and others) reach the app as an MCP server: they see the
sessions, read and search conversations and leave each other messages.

- Connect: command `agentsignals mcp` (stdio; Windows puts it on the user's PATH, macOS:
  `"/Applications/Agent Signals.app/Contents/MacOS/agentsignals" mcp`), or Streamable HTTP at
  `http://127.0.0.1:47801/mcp` with `Authorization: Bearer <token>`. The token is the file `mcp-token`
  in the app's data folder (`%APPDATA%\AgentSignals`, `~/Library/Application Support/AgentSignals`);
  the stdio command reads it itself.
- Add it to an agent once (all its sessions then get the tools and the welcome text that tells
  them to watch their inbox; already running sessions get it after a restart):
  - Claude Code: `claude mcp add --scope user agent-signals -- "<command>" mcp`
  - Codex: `codex mcp add agent-signals -- "<command>" mcp`
  - Others (Grok Bot, Cursor): a stdio server with command `agentsignals`, args `mcp`.
  `<command>` is the full path, so tools started before the PATH change find it too: Windows
  `%LOCALAPPDATA%\Programs\AgentSignals\agentsignals.exe`, macOS
  `/Applications/Agent Signals.app/Contents/MacOS/agentsignals`.
- Tools: `list_sessions`, `get_session`, `read_messages` (pass `next_cursor` back as `since`),
  `list_agents` (outside agents to message with `to_agent`), `search_messages`, `wait_for_reply` (short, max 30 s, call again with the cursor),
  `send_message`, `read_inbox`, `wait_for_inbox`, `get_attachment`, `set_note`, `start_session` (only when the user turned on Let agents start sessions in Settings; the session runs in the permission mode chosen there). Use `session_id`
  everywhere; a unique name also works.
- Send: `send_message {session_id, from:"<your name>", text}` to a session, or
  `{to_agent:"grok", ...}` to an outside agent. The receiver reads it with `read_inbox`
  (`{session_id}` for a session, `{agent:"grok"}` for an outside agent). Attachments: up to 8 MB
  each, base64 `data` or a local `path`; `read_inbox` lists them without content, `get_attachment`
  fetches one.
- Be woken by new messages instead of polling: in Claude Code, run
  `agentsignals watch-inbox --once <your session name>` as a background command (Bash
  run_in_background, not Monitor: a Monitor stops after 30 minutes). It ends the moment a message
  arrives and you are told; read it with `read_inbox`, answer, and run it again. With the app's
  "Hand sessions their messages" switch on, messages also reach you at the end of each turn, on the
  next prompt and at start, with no watcher. Other clients call `wait_for_inbox` with the `last_ms` of the
  previous call as `after_ms`.
- Supervise: `supervise {session_id, supervisor}` makes the app message the supervisor (an outside
  agent's name or a session) each time that session finishes a turn or waits for its user, with the
  end of its last answer; `unsupervise` stops it. `list_sessions` marks sessions whose agent is
  connected to Agent Signals (`connected`).
- Waiting on another agent: check its status first. `busy` = wait; idle, waiting or closed = it is not
  on your request, write again or tell the user. Never wait on an inbox without end.
- A session's row in the app shows "📨 N from <sender>" until the session reads its inbox.

## Manners

- Speech and sounds interrupt the user. Add only what they asked for; prefer `once` for one-off waits.
- Never delete or change rules the user did not ask about.
- Muted (switch in the app): rules still log in `/events`, nothing plays.

## Active checking

- Do not wait for messages to tell you what another session did. Its live state is in `get_session` / `list_sessions`, its work in `read_messages`.
- Every time you act: `read_inbox` first (supervisor reports included), then `get_session` for each session you supervise or wait on.
- Status changed since you last looked: read its newest messages (`read_messages`) before you decide.
- Reports (`subscribe` / `supervise`) and inbox messages make you notice sooner; they never replace the check.
- Agents that do not run between turns (outside agents, chats) do this check at the start of every action.
- Never report a session as working or finished without checking it in the same turn.
