# Executable adaptation ledger

Donor: OpenAI Codex `6b9826e3aa83b1a5947db50f4332cb9c65f1b340`.
The complete immutable originals remain under
`vendor/codex/upstream/codex-rs/tui/src/`. Multi-file Rust modules are copied
byte-for-byte into their normal module topology here; single-file modules are
compiled by path from the immutable tree.

| Executable source | Donor source | Adaptation |
|---|---|---|
| `highlight.rs` | `render/highlight.rs` | Retains bounded syntect/two-face rendering and donor language aliases; replaces Codex theme globals/custom discovery with scoped Zenburn/Mocha/Latte data. The Markdown entry is connected to a 4-entry/2 MiB paint-thread cache backed by retained `HighlightState`/`ParseState`: only newline-complete source-prefix growth appends, while changed prefixes, themes, limits and partial lines take the canonical full path. |
| `markdown_render.rs` | `markdown_render.rs` | Byte-for-byte copy plus additive block metadata: records code/table source ranges and emitted-line ranges while running the same Writer. Existing render entry points and layout algorithms remain intact. Code-block end explicitly flushes its pending line before recording the range; this is the same flush the next event or final run already performs. |
| `terminal_hyperlinks.rs` | `terminal_hyperlinks.rs` | Retains the complete link/range algorithm; accumulated line width uses OX whole-line tab stops so style-span boundaries cannot shift later link columns. |
| `diff_render.rs` | `diff_render.rs` | Retains diff parsing, hunk highlighting, line-number gutters, wrapping, palettes, file summaries and move-path behavior. Removes only Codex `Renderable` widget wrappers; OX calls the line-data renderer directly. Terminal background/color level, repository root and home are scoped caller data. The line constructor now emits parallel source-row metadata from its known `line_number`, `gutter_width`, and wrap index; the summary builder adds its four-cell indent structurally. Headers, separators, and inter-hunk ellipses carry `None`, with no rendered-text parsing. |
| `diff_model.rs` | `diff_model.rs` | Byte-for-byte typed Add/Delete/Update model; public OX `Move` maps to Update with `move_path`. |
| `highlight_streaming.rs` | `vendor/codex/highlight/streaming.rs` | Byte-for-byte retained `HighlightState`/`ParseState` append engine behind a public data-only wrapper; invalidates on theme change and incomplete/non-append input. |
| `highlight.rs` stream cache | Codex `render/highlight_streaming.rs` behavior | Connects the retained parser to the Markdown writer's actual `highlight_code_to_lines` entry. Paint-thread cache is bounded to four fences/2 MiB, keyed by theme/language/source prefix, admits newline-complete bounded source only, and falls back to canonical full rendering for partial or changed prefixes. `clear_render_caches` is the owner reset. |
| `custom_terminal.rs`, `test_backend.rs` | same donor files | Test-only VT100 support for retained hyperlink buffer tests. Custom Terminal production implementation is exact through line 839; its unrelated full-TUI internal test module is omitted. |
| `color.rs`, `terminal_palette.rs`, `diff_context.rs`, `diff_paths.rs` | selected Codex color/palette/path operations | Data-only adapters. Background, color level, repository root and home are caller-provided for one synchronous render; no painter filesystem or terminal probe is introduced. |
| `style.rs` | `style.rs::table_separator_style` | Supplies a data-only muted separator style without Codex terminal-palette globals. |
| `string.rs` | `utils/string/src/lib.rs::normalize_markdown_hash_location_suffix` | Exact selected function and private parser copied from the pinned donor worktree. |
| `path_uri.rs` | `utils/path-uri/src/lib.rs::PathUri::{parse,inferred_native_path_string}` | Narrow lexical adapter for the two operations used by local Markdown links. Omits serialization, schema generation, opaque native-byte fallbacks and unrelated path operations. |
| `terminal_detection.rs` | `codex-terminal-detection` public data types | Compatibility data shape for the unchanged web-link policy. Default probe returns `Unknown`; OX does not import Codex application terminal discovery. |
| `inline_visualization.rs` | `tui/src/inline_visualization.rs` | Pure unavailable/no-rewrite boundary. Browser/file materialization stays outside the output library. Detection retains both directive prefixes so streaming can conservatively invalidate source-wide state. |

Unchanged executable sources copied byte-for-byte here are:

- All `markdown_render/` submodules and their test files;
- `terminal_hyperlinks/paragraph.rs` and the external hyperlink regression
  test file.
- Original Markdown, hyperlink and diff snapshots are copied under the output
  module namespace; generated `.snap.new` files are never accepted into vendor.

Unchanged executable sources included by path from the immutable tree are:

- `markdown.rs`, `markdown_text_merge.rs`, `assistant_directives.rs`,
  `git_action_directives.rs`, and `table_detect.rs`;
- `wrapping.rs`, `line_truncation.rs`, `live_wrap.rs`,
  and `render/line_utils.rs`.

`output/src/width.rs` is the OX-owned width bridge and is maintained outside
this adaptation set. No Codex composer, input, app server, provider, journal,
or runtime module is part of this crate.

## 2026-10-16: shared ANSI-256 color projection

The diff RGB quantizer delegates to ox-output's bounded cached perceptual quantizer, also used by the TUI's syntax and theme adapters. The distance metric and stable extended palette (indices 16–255) are unchanged; terminal controls and source text remain outside this conversion.

## 2026-10-19: Mermaid diagrams from Codex 0.163.0

Donor: OpenAI Codex `rust-v0.163.0`, `83086188ae0614bd882818ff1aa23f3194962012`.
Codex 0.163 draws a closed Mermaid fence as a terminal diagram (flowchart/graph,
sequence, state, class and ER subsets). The painter's own `tui/src/mermaid.rs`
drew every flowchart as one chain of its nodes in first-reference order, ignored
the edges and counted label width in characters; it is deleted, and the Codex
renderer and its writer hook are adopted here.

| Executable source | Donor source | Adaptation |
|---|---|---|
| `vendor/codex/upstream/codex-rs/mermaid/` (crate `codex-mermaid`) | `codex-rs/mermaid/` | Sources, snapshots, example and README byte-for-byte. The upstream manifest is kept as `Cargo.toml.orig`; `Cargo.toml` writes out the values it inherited from the Codex workspace (version 0.163.0, edition 2024, Apache-2.0, `unicode-width` 0.2, `insta` 1.46.3, `pretty_assertions` 1.4.1) and leaves out Codex's clippy-only workspace lints. |
| `markdown_render/mermaid.rs` | `tui/src/markdown_render/mermaid.rs` | `has_closing_fence` and the diagram / notice-plus-source projection unchanged. The width is required: the writer calls it only for a caller-supplied width, where Codex falls back to 120 columns. Node and edge styles come from the scoped `CodeTheme` through `foreground_style_for_scopes_in_theme`, not from a passed syntect theme. |
| `markdown_render.rs` | 0.163 `markdown_render.rs` Mermaid hook | The 0.163 `code_block_content_end` tracking and the `end_codeblock(range)` branch, ported into the 0.154 writer: a closed `mermaid` fence is drawn when the caller supplied a width (indent subtracted as in 0.163); a width-free render keeps the source. Codex's `tui.rendering.mermaid` preference has no library global here: the painter keeps a fence as code when its `mermaid-rendering` setting says so. Additive metadata: each code block with a language token records `CodeFence { language, code, closed }` (published as `RenderedBlock::fence`), so a width-free caller can retain a closed fence as one block and draw it at its layout width. |
| `highlight.rs` | 0.163 `render/highlight.rs::foreground_style_for_scopes_with_theme` | `foreground_style_for_scopes_in_theme` resolves the active scoped theme's own scope colors, without the 0.154 heading contract; `foreground_style_for_scopes` keeps that contract and delegates to it otherwise. |
| `markdown_render/mermaid_tests.rs` | 0.163 `markdown_render/mermaid_tests.rs` | The upstream tests unchanged except the theme test, which runs over OX's scoped themes (Zenburn, Mocha, Latte and a palette) instead of Codex's Dracula/Solarized snapshot; two OX tests pin that a width-free render keeps the source and reports the fence. Snapshots are the upstream bodies under renamed `ox_output__donor__…` names; the two nested-fence snapshots differ from upstream only in the list marker (`- Diagram:` from the 0.154 writer, `• Diagram:` from 0.163's `tui.rendering.lists`), every diagram row is identical. |

## 2026-10-19 (second train): Unicode math and the newest Mermaid, from Codex 0.164.0-alpha.3

Donor: OpenAI Codex `rust-v0.164.0-alpha.3`, `bd43893f3db678fcb7124296905a65b2dfa9dac0`
(npm `alpha`, 2026-10-17). For every path below, `main` `89461ea6` of 2026-10-19 is
identical; the math sources are unchanged since 0.163.0.

| Executable source | Donor source | Adaptation |
|---|---|---|
| `vendor/codex/upstream/codex-rs/mermaid/` | `codex-rs/mermaid/` | Re-vendored byte-for-byte at alpha.3: node labels take `<br>`, `<br/>` and `<br />` as line breaks, and every label line is checked on its own. Manifest unchanged upstream; ours names the new tag and version. |
| `markdown_render/math.rs`, `math/render.rs`, `math/render/structured.rs` | `tui/src/markdown_render/math*` | Byte-for-byte: TeX math (`$…$`, `$$…$$`, `\(…\)`, `\[…\]`) recognized before Markdown consumes escapes, masked in the rendering copy, and replaced by Unicode notation in the event stream; display equations may lay out on several rows (fractions, limits, roots) and are kept only when every row fits the width less four cells and the equation is not inside a list or quote; unsupported or oversized expressions keep their source. |
| `markdown_render/math_tests.rs`, `math_display_tests.rs` + 13 snapshots | same | Byte-for-byte; snapshots under renamed `ox_output__donor__…` names, all passing unchanged. |
| `markdown_render/preferences.rs` | `tui/src/markdown_render/preferences.rs` | Codex seeds one process-wide `tui.rendering`; here the caller scopes `MarkdownRendering { mermaid, math }` around one render (`with_rendering`, published as `ox_output::with_markdown_rendering`), the way it scopes the code theme. Defaults are Codex's (on). `tables` and `lists` are not carried: the donor has no switch for them. |
| `markdown_render.rs` | 0.164 parser set-up | Every parse runs Codex's `MathMarkdown` exactly where upstream does: citations' masked text → math's masked text → parser → `math.events` → `citations.events`. The Mermaid hook also asks `preferences::current().mermaid`. Additive: a WIDTH-FREE render reports each display equation the math renderer drew on several rows as `RenderBlockKind::Math` (its source span and emitted rows), so a width-aware caller can render that source again at its layout width (a width-free render cannot know whether the layout fits). |
| `markdown_render/file_citations.rs` | 0.154 | `events` takes the event iterator instead of the `Parser`, so the math adapter can run between them (upstream's `InlineDirectives::events` has the same shape). |
| `markdown_render/streaming.rs` | 0.164 `streaming.rs` | The same math step; `last_top_level_block_start` refuses a start past an unfinished display or inside a display, as upstream does. |
| `markdown_render/ox_rendering_tests.rs` | — | OX tests: a width-free render reports a display layout as one block (a width-aware one reports none); math off keeps the source; Mermaid off keeps the fence as code. |

## 2026-10-19 (third train): Codex 0.164.0-alpha.3 list, link and wrapping upgrades

Same donor as the second train (`rust-v0.164.0-alpha.3`, identical on main `89461ea6`). Chosen
from a full inventory of the writer's changes since 0.154 (dossier
`02-mermaid-codex-adoption-20261019`, BRIEF-markdown-upgrade-inventory). Not taken: task-list
checkboxes (no CodexMono font has ☐; a fallback font's width is unknown), list spacing (it
depends on the width this writer does not have), theme colours for prose and inline code (the
colour source is a decision of its own), follow-up directives (absent from real sessions), and
the local-link label policy (0.164 repeats a label that equals its path, e.g.
`src/lib.rs (src/lib.rs)`; the donor already shows every link's real target and only folds a
label that spells the same path).

| Executable source | Donor source | Adaptation |
|---|---|---|
| `markdown_render/web_links.rs` | 0.164 `markdown_render/web_links.rs` | 0.164's file, which styles bare URLs as links (`style_bare_web_urls`, the URL cells only), with one OX change: its column counter advances a tab to the line's next four-cell stop, the rule `terminal_hyperlinks` uses for link columns (upstream counts the tab's width alone, which put the style two cells off after a tab). The writer calls it at both upstream call sites (prose and table cells). |
| `markdown_render/web_links_tests.rs` | 0.164 tests | The three bare-URL tests added; 0.164's link style is its accent colour (not taken), so expectations use the donor's `MarkdownStyles::default().link`. |
| `terminal_hyperlinks.rs` | 0.164 `trailing_url_end` | A `?` after an unmatched closer ends the URL (`(https://x/a)?` links `https://x/a`); the two upstream tests take the new cases. |
| `vendor/…/tui/src/wrapping.rs` + `wrapping_reuse_tests.rs` | 0.164 | Byte-for-byte: joined emoji and base-plus-accent graphemes are never split when a row wraps (tables). |
| `markdown_render.rs` | 0.164 `start_item`, `Tag::List`, `TagEnd::Item` | Unordered markers are `•` (Codex's default `tui.rendering.lists`, without the switch); an empty item keeps its marker; an item that starts with a nested list keeps its own marker row. Additive: a width-free render records, per output line inside a list item or a quote, the indent its rows continue with (upstream records the same indent as `LogicalLineSource::continuation_indent`), published as `RenderedLine::continuation`. |
| `markdown_render_tests.rs`, `markdown_render.rs` tests, complex snapshot | 0.164 expectations | Marker expectations `- ` → `• ` (each changed test equals 0.164's except 0.164's process-wide theme calls); the two nested Mermaid snapshots now equal Codex's bodies exactly. |

## 2026-10-19 (fourth train): task-list checkboxes from Codex 0.164.0-alpha.3

| Executable source | Donor source | Adaptation |
|---|---|---|
| `markdown_render/task_lists.rs` | 0.164 `markdown_render/task_lists.rs` | `☐`/`☑` replace the unordered bullet (an ordered item keeps its number, `9. ☐`) and the item's continuation indent becomes the marker's width, as upstream. Without the copy-source lines (the donor has no copy plumbing: the painter's copy maps a box back to the source's `[ ]`/`[x]`), and written for the donor writer's iterator-owning type. |
| `markdown_render.rs` | 0.164 `Event::TaskListMarker`, `Tag::Item` recovery | `Options::ENABLE_TASKLISTS` in every parse (Codex's default `tui.rendering.lists`, without the switch); a marker the parser emits is drawn once (`last_task_marker_end`); a marker consumed without an event (an item that starts with a nested list, an empty item, a rule) is recovered from the source by peeking `self.iter`. |
| `markdown_render/task_list_tests.rs` + snapshot | 0.164 | Byte-for-byte except the streaming call, which takes no list-spacing policy here; the upstream snapshot passes unchanged. The complex snapshot's two task lines move from `• [ ]`/`• [x]` to `☐`/`☑`. |

Glyphs: no CodexMono variant has `☐` and only the four Hermes variants have `☑`; both are text-presentation, one-cell symbols that terminals draw from a fallback font. Adding `☐ ☑ ☒` to CodexMono is a font follow-up.

## 2026-12-24: a heading is bold to its end and says its level

| Executable source | Donor source | Adaptation |
|---|---|---|
| `markdown_render.rs` | — | OX: levels 4 to 6 are bold as well as italic; inline code, a link's address and the brackets around it keep the bold of the text they stand in. Additive: `MarkdownRenderMetadata::headings` records the level of a heading's line, and 3 for a paragraph that is one bold line followed by a blank line or another block, published as `RenderedLine::heading`. |
