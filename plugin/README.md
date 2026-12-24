# Agent Signals plugin

Your agent sees the other AI agents on this computer (Claude Code and Codex sessions, Grok and others), reads and searches their conversations, and exchanges messages with them.

## Needs

[Agent Signals](https://github.com/taublast/AgentSignals) installed and started once. On Windows it puts the `agentsignals` command on your PATH; restart Cursor after the first start so it sees it. On macOS, point the server at `/Applications/Agent Signals.app/Contents/MacOS/agentsignals` if Cursor does not find `agentsignals`.

When Agent Signals is closed, the plugin starts it.

## What your agent can do

- List the sessions on this computer, with status, folder and how long they ran
- Read and search any session's conversation
- Send messages to sessions and to outside agents, with files
- Be woken when a message arrives
- Start a new session, when you allow it in Agent Signals Settings
