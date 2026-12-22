ox — OX terminal interface for the sibling ox-runtime
Markdown pipe tables use width-aware grid/record layout; source remains available
through response detail/copy. OX_SANDBOX=read_only|workspace_write enables macOS
restricted tools. OX_APPROVAL=ask_writes asks before model write/edit/bash tools;
respond with /approve APPROVAL_ID or /deny APPROVAL_ID. Approval never removes the
sandbox. Nested approvals show their agent path and reach the root UI.
OX_AGENT_CONFIG='{"max_depth":2,"default_subtree_slots":2}' enables nested
delegation; /agents shows effective config-owned scope and OX/OX depth labels.
Default root capacity is 1024 descendants, not eager process creation. There is
no fixed agent-count ceiling above config. Graph mail: /agent network,
/agent post ADDRESS MESSAGE, /agent receive, /agent ack DELIVERY_KEY;
upward: /agent report MESSAGE, /agent ask_parent MESSAGE, /agent escalate MESSAGE.
Graph communication never grants execution or approval authority.

Usage: ox [--session PATH] [--once PROMPT | --login PROVIDER | --logout PROVIDER]
       ox list
       ox update [--check]
       ox --help | --version

The OXv0 development entry is bin/ox. The native executable is ox and discovers
the sibling ox-runtime executable. `ox update` delegates to OpenCLIs
(`openclis set update` for a managed product set, or `openclis update ox` with
`ox-runtime` for individual packages); `--check` inspects without installing,
and source builds report that they are rebuilt from source.

OX_RUNTIME_SOCKET_DIR selects a short absolute private root RPC directory,
independently of OX_HOME, OX_CODING_AGENT_DIR and OX_AUTH_DIR. Configure the same
directory for the runtime and its viewers; an invalid explicit value is refused.
New roots use it without moving session or credential files. Existing running
roots keep their original endpoints. See RUNTIME-SOCKETS.md for path budgets.

Without arguments, opens the interactive TUI. `ox list` is a read-and-leave
session door: `1` live, `2` tree, `3` all. Enter attaches a free live root or
resumes a recorded journal, refuses a busy root or a recorded child, and q
returns to the shell.
Configure OXV0_MODEL and OXV0_PROVIDER (xai, openai, openai-codex, anthropic), or OXV0_BASE_URL
and optional OXV0_API_KEY for an explicit compatible endpoint.
Credentials are managed by ox-runtime login [provider] [--api-key].
Codex subscriptions: /login openai-codex, then /model openai-codex/gpt-5.5.
/thinking lists the selected model's supported reasoning levels.

Interactive: /login, /logout, /model, /thinking, /session, /resume, /tree,
/name, /new, /compact, /trust, /copy, /export file.html, /export file.jsonl,
/import file.jsonl, /quit.
Subagents: /agents lists children; /agent spawn TASK starts a task-only child
without tool permissions; /agent send CHILD_ID MESSAGE supplies another instruction;
/agent wait CHILD_ID waits up to ten seconds; /agent cancel CHILD_ID requests
cancellation; /agent close CHILD_ID closes a terminal child; /agent resume
CHILD_ID TASK explicitly continues its saved context in a new attempt.
Models can use the native agent tool for the same operations and explicit limits.
Parent exit stops its children; journals remain available for inspection/recovery.
/settings → Code theme selects zenburn, mocha or latte for syntax and diff colors.
Scroll mode: /settings → TUI mode = scroll (or ox --inline) runs the same loop
in the terminal's own scrollback instead of the alternate screen. Completed blocks
are written once and stay in the shell history; the prompt, notices and live
status are a bounded region redrawn in place. Everything works the same — editing,
menus, slash and bash commands, streaming, Escape, resize — except that the host
terminal owns the mouse and scrollback, Home/End move within the draft, and a
resize that would reflow the live region is refused rather than guessed.
Code theme updates existing code/diff colors and is saved for subsequent launches.
Blocks whose layout settings have changed retain their old rendering until replay.
/detail opens the latest completed response as source without expanding the transcript.
F4 opens the same detail view while preserving an unsubmitted editor draft.
Right-click a completed assistant response to inspect that response's source,
including earlier responses in the current transcript. Left drag still selects.
Right-click a completed tool card to inspect its full available text result (or
numbered edit diff), including text hidden by card folding. Existing secret
redaction remains applied. Detail history includes responses and tool results.
In detail: arrows/wheel scroll, PageUp/PageDown move ten rows, Ctrl+X copies the
complete source including tabs and Markdown fences, Esc closes the overlay.
Up/Down scroll within a response; Left/Right select the previous/next completed
response from the history captured when detail opened.
/reload refreshes display settings, skills and prompt templates; context files
are read again on the next request. /debug writes screen geometry and state
without conversation text or message payloads.
!command runs a shell command; !!command excludes its output from model context.
Attach files with @path or @"path with spaces" in an interactive prompt. Paths
resolve against the active session directory. Ctrl+V image paste inserts an explicit
attachment reference. If OX cannot load an attachment, the draft stays in the editor.
Images can be queued during streaming or compaction. Escape/Alt+Up restores held
image bytes as private cached attachments, even if the original file changed.
Queue admission or restoration failures retain drafts. --once also accepts @file arguments.
Escape cancels running work. Unsupported commands/settings report an error;
--once returns nonzero on failure. HTML exports the active branch as escaped text.

See TRY.md for supported authentication adapters and current limitations.
Canonical sessions live in ~/.ox/sessions; OX_HOME selects a different OX root.
The terminal consumes the shared canonical Rust reducer over runtime JSONL.
To import an older OX journal, run ox-runtime import-session FILE, then
resume the printed path with ox --session PATH. Original files remain unchanged.
OX_RUNTIME_BIN selects the engine.
Credentials default to ~/.ox/auth; OX_AUTH_DIR selects a single existing auth owner.
