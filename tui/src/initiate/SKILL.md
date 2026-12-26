---
name: ox
description: Run and verify the OX terminal, one-shot questions, conversations and their lists, sign-ins, MCP servers and hooks, with the paired engine ox-runtime.
allowed-tools: Read, Bash
---

Use for the interactive native pair or one-shot command verification.
Read initiate.md for CLI usage. `ox --once 'PROMPT'` into a pipe prints only the answer.
Keep the engine next to the TUI.
The painter delegates authentication, HTTP, shell execution and session writes
to the engine. Test with isolated HOME before using a live account.
