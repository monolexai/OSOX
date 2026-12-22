# OSOX

OSOX is the shared terminal and provider library for
[OX](https://github.com/monolexai/OXv0) and
[OXnet](https://github.com/monolexai/OXnet). Start with either application
to run an agent. This workspace builds the terminal and its shared libraries.

## Get the terminal

`ox` is installed together with its engine:

```sh
curl -fsSL https://openclis.com/install.sh | sh -s -- ox
```

The same files are attached to each
[release](https://github.com/monolexai/OSOX/releases).

## Build the terminal

Use stable Rust, Git and a C toolchain. On Debian or Ubuntu, install
`pkg-config`, `libssl-dev` and `libdbus-1-dev` for native dependencies.

```sh
cargo build --locked --release -p ox-tui --bin ox
./target/release/ox --version
```

## How the parts fit

- [tui](tui) reads input, tracks the visible conversation and writes terminal
  updates. It uses [native terminal I/O](https://github.com/monolexai/presentation-contracts).
- [output](output) converts Markdown, code, equations and diffs into styled
  lines. Streaming output keeps the stable part of the response in place.
- [ai](ai) connects to model providers. [auth](auth) selects credentials.
- [protocol](protocol) and [wire](wire) define records exchanged with the
  host. The host runs tools and records the results.
- [session-markdown](session-markdown) presents the selected conversation
  branch as Markdown.

See [terminal commands](tui/src/initiate/initiate.md) and
[runtime sockets](RUNTIME-SOCKETS.md) for integration settings.

## Licensing

Monolex code is licensed under [Apache-2.0](LICENSE). Preserve the
[model data license](NOTICE), [Codex notices](vendor/codex/NOTICE),
[adaptation notes](output/src/donor/MODIFICATIONS.md) and
[WebP licenses](vendor/image-webp). The [syntax and theme notices](NOTICE.two-face)
come from [two-face 0.5.1](https://github.com/CosmicHorrorDev/two-face/blob/v0.5.1/generated/acknowledgements_full.md).
