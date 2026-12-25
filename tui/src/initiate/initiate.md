ox — OX in a terminal, on the engine ox-runtime

Usage: ox [--session ID|PATH] [--new] [--model PROVIDER/ID] [--thinking LEVEL] [--clean]
       ox session [ID | new] [--model PROVIDER/ID] [--thinking LEVEL]
       ox --once PROMPT [@file]
       ox list
       ox update [--check]
       ox --login [PROVIDER] | --logout [PROVIDER]
       ox login | logout | providers | logged-in | hooks | mcp | status | start | stop
          | restart | logs | take-over | resident | remote | send ...
       ox --help | --version

A word ox does not know goes to the engine; ox-runtime --help tells what each does.
ox discovers the ox-runtime beside it, else on PATH. `ox update` delegates to OpenCLIs
(`openclis set update` for a managed product set, or `openclis update ox` with
`ox-runtime` for individual packages); `--check` inspects without installing,
and source builds report that they are rebuilt from source.

Without arguments, opens the interactive TUI. `ox session` opens one conversation
without the list beside it. `ox list` is a read-and-leave session door: `1` live,
`2` tree, `3` all. Enter attaches a free live root or resumes a recorded
conversation, refuses a busy root or a recorded child, and q returns to the shell.

ox --once asks in a new conversation, or in the one --session names, and exits. In a
terminal it draws the answer. Into a pipe or a file it prints the answer alone; what
went wrong goes to standard error, and the exit status is 0 only for an answer.

One service keeps every conversation. It starts by itself, goes on when a window is
closed, and is replaced after an update when nothing runs in it. The store is in
~/.ox/host, or in ~/.oxv1/host where an earlier version made it. OX_HOME,
OX_CODING_AGENT_DIR, OX_CODING_AGENT_SESSION_DIR or --session-dir give a store and a
service of its own in `host` below that folder.
Conversations an older ox kept in ~/.ox/sessions are listed with the others. OX takes
such a conversation over when it is opened, under the same id; its file stays as it is.

Limits of a conversation, kept wherever it is opened next:
OX_SANDBOX=read_only|workspace_write (macOS), OX_APPROVAL=ask_writes,
OX_TOOL_POLICY=read_only|none, OX_CLEAN=1 or ox --clean. off, never, inherit and 0
lift them. Answer a question for permission with /approve or /deny.

Credentials are managed by ox login [PROVIDER] [--api-key] or /login.
Codex subscriptions: /login openai-codex, then /model openai-codex/gpt-5.5.
/thinking lists the selected model's supported reasoning levels; auto asks a small
model before each question how much thinking it needs.

Interactive: /login, /logout, /model, /thinking, /session, /resume, /tree,
/name, /new, /compact, /trust, /copy, /export file.html, /export file.jsonl,
/import file.jsonl, /quit.
Subagents: /agents lists children; /agent spawn TASK starts one; /agent send CHILD_ID
MESSAGE supplies another instruction; /agent wait CHILD_ID waits up to ten seconds;
/agent cancel CHILD_ID requests cancellation; /agent close CHILD_ID takes no more
input; /agent resume CHILD_ID TASK continues it. From a child: /agent report MESSAGE,
/agent ask_parent MESSAGE. /agent receive reads what the children wrote.
Models use the Task tool for the same work, on this machine or another one signed in
to the same account.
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
Markdown pipe tables use width-aware grid/record layout; source remains available
through response detail/copy.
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

OX_RUNTIME_BIN selects the engine.
Credentials default to ~/.ox/auth; OX_AUTH_DIR selects a single existing auth owner.
