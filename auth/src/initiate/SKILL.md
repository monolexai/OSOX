---
name: ox-auth
description: Manage OX runtime provider login and credential ownership.
allowed-tools: Bash
---

# OX authentication

Use when developing or operating OX provider login, logout or credential lookup.
Read [initiate.md](initiate.md) for the command surface.

Keep tokens out of TUI events, sessions, logs and command arguments. Use the
public ox_auth API from the runtime; do not read or rewrite the auth JSON directly.
Authentication support and implemented runtime provider adapters are separate.
