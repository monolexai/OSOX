# OX

**Lightweight AI agents. One question. Multiple machines.**

OX is a native AI agent you use from a terminal. Give two agents the same question, let them explore independently, and hand one of them a clue from the other while it works. Keep the alternative explanation open until you have enough evidence to decide.

Start on one machine with `ox`. When a file or a tool lives on another of your computers, an agent can work there and bring its finding back to the original task.

[Start here](#start-a-session) · [Try two branches](#try-two-branches) · [Use another computer](#when-the-evidence-lives-elsewhere) · [Build from source](#build-from-source) · [Documentation](https://docs.monolex.ai/guides/ox)

| What you can do | What we observed |
| --- | --- |
| **Keep competing explanations open** | One service with the windows of **eight conversations** used a median physical footprint of **31.3 MiB** between turns on Apple silicon. [Measurement details](#why-keep-several-conversations-open) |
| **Work across machines** | **Mac ↔ Linux** workspace reads succeeded in both directions. [How the result returned](https://docs.monolex.ai/guides/ox-machines#what-recovery-looked-like) |

## What makes this a graph?

Imagine an instrument archive containing a single measurement. The sensor read **100**, the instrument reported **100**, and the profile was called **standard**. Two machines have a file with that name.

![A worked example. An archive branch sends a missing-version clue to a lookup branch. A comparison finds two rules that agree at 100 but disagree at 200.](assets/inquiry.svg)

One agent opens the archive. Its sibling is about to check whether the file still exists. Then a finding of the first agent crosses the tree. *The archive saved the name but no version.* The sibling now has a better question. Do those files contain the same rule?

| Raw input | Machine A uses `x` | Machine B uses `1.02 × x − 2` |
| ---: | ---: | ---: |
| 100 | 100 | 100 |
| 200 | 200 | 202 |

A child compares the rules. Its own child finds a reading that separates their predictions. The original observation still fits both. A historical record tying one rule to the run would settle the question.

This is an illustration of the [Graph of Thinking](https://docs.monolex.ai/guides/ox-thinking). Solid lines show who opened a conversation. The dotted arrow shows where the clue went.

## Start a session

Install `ox` through OpenCLIs. That brings `openclis`, `openclis-vault`, `ox`, its engine `ox-runtime`, `monosystem` and `monostatus`.

```sh
# macOS / Linux
curl -fsSL https://openclis.com/install.sh | sh -s -- ox
```

```powershell
# Windows (PowerShell)
$env:OPENCLIS_WITH="ox"; irm https://openclis.com/install.ps1 | iex
```

If OpenCLIs is already installed, run `openclis install ox`. For the full OpenCLIs suite see [Install OpenCLIs](https://monolex.ai/openclis/install/), or [build it yourself](#build-from-source). Each [release](https://github.com/monolexai/ox/releases) also has one archive per platform with `ox` and `ox-runtime`. Unpack it and put the folder on your `PATH`.

Open a new terminal in your project and run

```sh
ox session new
```

Use `/login` to sign in to a provider and `/model` to choose an available model. Model requests use that account. Type `/help` for session commands or `/hotkeys` for keyboard shortcuts.

You can switch providers from the terminal. Options include Codex subscriptions, Anthropic and xAI. Available models depend on your credentials and the selected provider. Use `/thinking` to see the reasoning levels your model offers.

| When you want to… | Use |
| --- | --- |
| Open OX with your conversations beside it | `ox` |
| Start one conversation without the list | `ox session new` |
| Return to an earlier conversation | `/resume`, or `ox session` from the shell |
| Browse all conversations and stop one that runs | `ox list` |
| Ask one question from a script | `ox --once 'PROMPT'` |
| Check for or install an update | `ox update --check` or `ox update` |

## Try two branches

Ask for branches in plain words, or open them yourself. Enter these commands separately inside the session. Each branch gets the facts it needs in its task. Neither needs to read your files.

```text
/agent spawn An archive says standard and records 100 in, 100 out. What evidence would identify the exact profile?
```

```text
/agent spawn Compare x and 1.02*x-2 at 100. Find an input where they disagree and give both predictions.
```

`/agents` shows the ID of each branch, how far it is and what it was asked. Put the ID of the comparison branch in the place of `ID` below.

```text
/agent send ID The archive has no version. What should we preserve before both machines are retired?
```

A branch that has finished takes up its work again with your message and still knows what it did before. Read its next answer to see whether the clue changed the investigation.

## Why keep several conversations open?

A promising explanation can arrive before the observation that challenges it. Keeping a branch available lets you return to the exact reasoning you want to question.

One service in the background keeps every conversation, and each window is a small program beside it. These are December 1, 2026 measurements on Apple silicon.

| Open conversations | Physical footprint, service and windows |
| ---: | ---: |
| 1 | 13.8 MiB |
| 4 | 21.2 MiB |
| 8 | 31.3 MiB |

Each conversation completed eleven turns with eight-byte replies from a fixed local server. Requests ran one at a time. We sampled memory one second after the final turn and took the median of three runs. The [trial data](https://github.com/monolexai/ox-runtime/blob/main/assets/resident-trials.csv) is kept with the engine. Active tools and simultaneous model calls have different costs. See [how OX memory was measured](https://docs.monolex.ai/guides/ox-performance).

## When the evidence lives elsewhere

The **Brain** is the work of comparing explanations. A **Hand** is a machine acting in its own workspace. The same machine can do both. Your judgment narrows the investigation, a role we call the **Funnel**.

If the only surviving profile lives on a lab machine, an agent can read it there. Install `ox` on both computers and sign in to the same Monolex account on each. That is the whole setup.

```sh
monosystem login
```

Then name the computer in your request.

> On my lab machine, read ~/archive/profile.txt and return the first line exactly, including punctuation. If the file cannot be read, tell me what prevented it.

[How remote delivery works, and what another computer may do here](https://docs.monolex.ai/guides/ox-machines)

## Build from source

Use stable Rust, Git and a C toolchain. On Debian or Ubuntu, install `pkg-config`, `libssl-dev` and `libdbus-1-dev` for native dependencies.

```sh
git clone https://github.com/monolexai/ox.git
git clone https://github.com/monolexai/ox-runtime.git
cargo build --locked --release --manifest-path ox/Cargo.toml -p ox-tui --bin ox
cargo build --locked --release --manifest-path ox-runtime/ox-runtime/Cargo.toml --bin ox-runtime
mkdir -p ox-build
cp ox/target/release/ox ox-runtime/ox-runtime/target/release/ox-runtime ox-build/
./ox-build/ox --version
./ox-build/ox
```

Keep the two programs in one folder. `ox` starts the `ox-runtime` beside it.

## How the parts fit

This repository holds the terminal program and the libraries it shares with the engine. The [engine](https://github.com/monolexai/ox-runtime) runs the tools, records the results and keeps the conversations.

- [tui](tui) reads input, tracks the visible conversation and writes terminal updates. It uses [native terminal I/O](https://github.com/monolexai/presentation-contracts/tree/main/tauri-apps/lib-terminal-io).
- [output](output) converts Markdown, code, equations and diffs into styled lines. As an answer streams in, the settled part stays in place and only the changing tail is drawn again.
- [ai](ai) connects to model providers. [auth](auth) selects credentials.
- [protocol](protocol) and [wire](wire) define the records exchanged with the engine.
- [session-markdown](session-markdown) presents the selected conversation branch as Markdown.

See [terminal commands](tui/src/initiate/initiate.md) and [runtime sockets](RUNTIME-SOCKETS.md) for integration settings.

## Contributing

| If your change concerns… | Start here |
| --- | --- |
| Screen rendering, input and model connections | This repository · [Presentation libraries](https://github.com/monolexai/presentation-contracts) |
| Branches, tool calls, history and other machines | [The engine](https://github.com/monolexai/ox-runtime) |
| Shared records and usage estimates | [Canonical core](https://github.com/monolexai/canonical-core) · [Pricing](https://github.com/monolexai/monometer-pricing) |

For a bug report, include your OS, `ox --version`, the shortest sequence of actions and what you expected to see. Remove credentials, private paths and conversation content. For a performance change, describe the workload, process group and sampling point. [Research questions](https://docs.monolex.ai/guides/ox-research)

## License

Monolex code is licensed under [Apache-2.0](LICENSE). Preserve the [model data license](NOTICE), [Codex notices](vendor/codex/NOTICE), [adaptation notes](output/src/donor/MODIFICATIONS.md) and [WebP licenses](vendor/image-webp). The [syntax and theme notices](NOTICE.two-face) come from [two-face 0.5.1](https://github.com/CosmicHorrorDev/two-face/blob/v0.5.1/generated/acknowledgements_full.md).
