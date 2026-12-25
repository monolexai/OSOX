# ox-output

`ox-output` is the output-only boundary around the pinned Codex 0.154.0
Markdown, hyperlink, table and diff algorithms, the Codex Mermaid renderer
(`codex-mermaid`, vendored unmodified) and Codex's Unicode math, both at
0.164.0-alpha.3. It has no composer, keymap,
slash-command, provider, credential, journal, process or terminal-backend owner.

Public data APIs:

- `render_markdown` / `render_markdown_with_theme`: complete width-aware lines;
- `render_markdown_source[_with_blocks][_and_theme]`: width-free logical lines,
  links, exact stable/mutable source split and code/table emitted ranges; a
  code block with a language carries its `fence` (language, code, closed);
- a width-aware render draws a closed `mermaid` fence as a diagram for that
  width, or keeps its source under a dim reason when it does not fit or uses
  syntax outside the supported subsets; a width-free render keeps the source;
- TeX math becomes Unicode notation in every render; a width-free render
  reports a display equation laid out on several rows as a `Math` block
  (render its source again at the layout width: the layout when it fits, the
  source when it does not); `math_spans` says where display equations are,
  for a caller that keeps a rendered prefix of a growing text;
- `with_markdown_rendering(MarkdownRendering { mermaid, math }, …)`: the
  caller's switches for one render (Codex's `tui.rendering`; on by default);
- a width-free line inside a list item or a quote carries its `continuation`
  indent (the item's text column, the quote's `> `) for a caller that wraps it;
- a heading's line carries its level in `heading`, 1 to 6; a paragraph that is
  one bold line carries 3 once a blank line or another block follows it;
- `render_diff[_detailed]`: typed add/delete/update/move rendering with explicit
  cwd, width, theme, palette depth, background, repo root and home;
- `StreamingCodeRenderer`: explicit retained append state;
- the Markdown writer's normal highlighting entry also uses the same bounded
  retained parser automatically for newline-complete source growth;
- `clear_render_caches`: renderer-generation/transcript-owner reset.

`RenderedLine.source_range` and `soft_wrapped` remain `None` where the donor
writer discards that mapping. `RenderedBlock.normalized_source_range` always
indexes `normalized_source`; `source_range` indexes the caller's raw source only
when fenced-Markdown normalization was identity. Consumers must not infer that
one rendered line equals one source newline.

The exact adaptation ledger is [src/donor/MODIFICATIONS.md](src/donor/MODIFICATIONS.md).
Immutable donor sources and baseline snapshots remain under
`vendor/codex/upstream`; mechanically renamed snapshot copies let `insta` test
the same bodies from this crate without writing into donor custody.
