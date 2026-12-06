# folio — a local, private "Notion page" for markdown in git repos

## Context

You keep plans, specs and backlogs as markdown inside git repos. You want Notion's page feel (rich blocks, editable tables, rendered mermaid) without the notes going to any cloud, plus a view of how each file changed over its git history. Nothing off-the-shelf does all of it: Obsidian + git plugin is a desktop app, Gollum has git history and a local server but no WYSIWYG.

Outcome: `cd <any folder> && folio start` opens a browser tab on `127.0.0.1` where you browse, edit, save, look back through history, restore and commit markdown files.

**Decided by you**

| Decision | Choice |
|---|---|
| CLI | Rust, as small and portable as possible, no full HTTP server |
| Request handling | `tiny_http` crate (sync, single thread, no async runtime) |
| Git | view timeline + restore a version + commit from the app |
| Name / place | `folio`, in its own repo |

## Approach

One Rust binary. The editor (JS) is built once, gzipped, and baked into the binary with `include_bytes!`. Git is called as a subprocess (`git` on PATH), so no git library. Runtime needs: the binary + git. Build needs: cargo + Node 22.

**Approaches considered for editing**

| Way | Trade-off | Verdict |
|---|---|---|
| Milkdown Crepe, whole-file save | Least code, but every save rewrites the whole file in the editor's style, so the git timeline fills with noise | no |
| Click one block to edit its raw markdown | Exact bytes, but not WYSIWYG and tables need a hand-built grid | no |
| **Milkdown Crepe + block-level save** | Notion feel out of the box; a small pure function keeps untouched blocks byte-identical | **picked** |

Milkdown Crepe 7.23.1 (MIT), confirmed from its source: block handle/drag (`BlockEdit`), table add/delete/align/drag rows and columns, code-block preview passthrough (`renderPreview`, `previewOnlyByDefault`), `getMarkdown`, `setReadonly`, `on`. It does **not** understand YAML headers.

### Layout

```
folio/
  Cargo.toml            tiny_http, getrandom; release profile tuned for size
  src/main.rs           CLI, routes, path guard, git calls (one file)
  tests/api.rs          spawns the real binary against temp git repos
  web/
    package.json  vite.config.js  index.html  gz.mjs
    src/main.js         file tree, editor, timeline wiring
    src/splice.js       block-level save (pure function)
    src/gitparse.js     parse git log / word-diff text (pure functions)
    src/style.css
    test/*.test.js      node --test
    dist/               built + gzipped, git-ignored
  docs/superpowers/specs/2026-12-06-folio-design.md
  README.md             build, install, known limits
```

### Rust side (`src/main.rs`)

- `folio start [--no-open]`: root = current dir. Bind `127.0.0.1:0` (OS picks the port), make a 128-bit token with `getrandom`, print and open `http://127.0.0.1:<port>/#t=<token>` (`open` / `xdg-open` / `cmd /c start`). Hand-rolled arg match, no clap.
- At start: `git rev-parse --show-toplevel` and `--show-prefix`. No repo → editing still works, history routes answer "not a git repository".
- Every git call: `Command` with an argument array (never a shell), `-c core.quotepath=off` (file names may be non-ASCII), `--` before paths, sha checked against `^[0-9a-f]{7,40}$`, `GIT_OPTIONAL_LOCKS=0` (agents commit while you read), `GIT_LITERAL_PATHSPECS=1` everywhere but `ls-files` (else committing `notes[1].md` also takes `notes1.md`).
- **History calls run from the repo top** with the name git printed for that commit, so they work when folio is started in a subfolder and across renames. Those old names are checked lexically only (they may no longer exist on disk).
- No JSON, so no serde: bodies are raw text, git output is passed through and parsed in JS.

| Route | Does |
|---|---|
| `GET /`, `/app.js`, `/app.css` | embedded gzip bytes, `Content-Encoding: gzip`; `/` carries the CSP header |
| `GET /api/files` | `git ls-files -co --exclude-standard -z -- '*.md' '*.markdown'`; outside a repo, a `std::fs` walk that skips dot-folders, `node_modules`, `target` |
| `GET /api/file?path=` | file bytes + `X-Version: <mtime_ns>-<len>` |
| `PUT /api/file?path=` | existing file: needs the `X-Version` the page loaded, mismatch → 409, then temp file + rename onto the resolved target, keeping its permissions (a symlinked note stays a symlink). New file: `X-Version: new`, written with `create_new`, so it can never overwrite |
| `GET /api/log?path=` | `git log --follow --name-only --format=%x1e%H%x1f%aI%x1f%an%x1f%s`; zero commits → empty list |
| `GET /api/show?rev=&path=` | `git show <sha>:<name at that commit>` (markdown only; may be a name outside the start folder if the file was moved in) |
| `GET /api/patch?path=[&rev=]` | with rev: `git log -1 -p --follow --word-diff=porcelain --format= <sha> -- <name>`; without: `git diff --word-diff=porcelain HEAD -- <path>` |
| `GET /api/status?path=` | `git status --porcelain -- <path>` |
| `POST /api/commit?path=` | body = message (non-empty); `git add -- <path>` then `git commit -m <msg> --only -- <path>`; returns git's output, hooks run as usual |
| `GET /raw/<path>` | local images only (png, jpg, gif, svg, webp) for `![](…)` |

**Guards (point 1: nothing leaves, nothing gets in)**

- `Host` header must be `127.0.0.1:<port>` or `localhost:<port>` (stops DNS rebinding).
- `/api/*` needs the token in an `X-Token` header, compared in constant time. A custom header also makes browsers preflight cross-site calls, which we never answer, so other websites cannot call the API. The token never appears in a query string.
- `/raw/` answers only `Sec-Fetch-Site: same-origin` + `Sec-Fetch-Dest: image`, and sends `nosniff` + `Content-Security-Policy: sandbox`, so a hostile SVG cannot be opened as a page and run script.
- Path guard: relative only, no `..`; the canonical path (of the parent, for a file that does not exist yet) must stay under the canonical root, so symlinks cannot escape. Read and write only `.md` / `.markdown`.
- `Host`, token and `Content-Length` (cap 10 MB) are checked **before** the body is read, so a stalled or oversized request cannot hold the single thread.
- CSP on the page: `default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'`. The page cannot reach the network, so remote images in a note stay blank.

### Web side

- Three columns: file tree (nested `<details>`), editor, timeline. Vanilla JS + Crepe, light theme.
- **Open:** fetch file → strict UTF-8 decode → cut a leading YAML header off and show it in a small raw text box → rest goes to Crepe. A file that is not valid UTF-8 opens read-only.
- **Mermaid:** bundled locally, hooked into `renderPreview` for language `mermaid`, preview shown by default, `securityLevel: 'strict'`.
- **Save** (Cmd/Ctrl+S, explicit, "unsaved" dot, leave-page warning) follows five rules:
  1. A block you did not change keeps its exact bytes, also when you drag it elsewhere (blocks are matched by their normalized text, not by position).
  2. Source the editor does not show (link reference definitions, which Milkdown folds into the links) is never dropped; it stays where it was.
  3. Only changed or new blocks are written in the editor's style.
  4. At open, folio checks it can map every source block to an editor block. If it cannot, the file opens read-only with the reason; "Edit anyway" warns that saving will reformat the whole file.
  5. Before writing, the result is re-parsed and must equal what the editor shows. If it does not, folio asks before writing the editor's whole output. Worst case is a noisy diff you agreed to, never silent wrong content.
  
  Then `PUT` with `X-Version`; on 409 offer reload or overwrite.
- **On window focus:** if the file changed on disk and nothing is unsaved, reload it (agents edit these files while you read).
- **Timeline:** top row "Working copy" (status, show changes, message box, **Commit** = save then commit). A file git does not know yet shows as "new, not committed" with its whole text as added. Below, one row per commit: short sha, date, author, subject.
  - Click a commit → that version, rendered, read-only, with a banner: Back / Show changes / **Restore this version**.
  - Show changes → git's word-level diff as `<ins>` / `<del>` (line diffs read badly on long markdown paragraphs).
  - Restore → after a confirm, writes that version's exact bytes to the working file (uncommitted, so git can undo it).
- **New note:** asks for a path ending in `.md`, creates it.

### Size

`opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true`. Editor files are gzipped at build time and served as-is, so no decompression code in Rust. Crepe's LaTeX feature is off (drops KaTeX and its fonts). The bundle, mostly mermaid, decides the final size; step 2 measures full `mermaid` against `@mermaid-js/tiny` and takes the smaller one that still draws the diagrams. Expect a few MB in total, the Rust part under 1 MB. I will report the real number.

## Steps

Tests come before the code they cover.

1. **Repo + design doc.** `git init`, write this design as `docs/superpowers/specs/2026-12-06-folio-design.md`.
2. **Spike (throwaway, not kept):** bare Vite page with Crepe, to pin down what could not be confirmed from source:
   - the exact `renderPreview` signature with mermaid; that Milkdown's parser and serializer (`remarkCtx` / `parserCtx` / `serializerCtx`) are reachable; what Crepe's `preserveSource` option does (if it already keeps untouched source, `splice.js` shrinks or goes away); a hook to point relative image paths at `/raw/`;
   - **round-trip audit:** one fixture with every construct (image alt and title, code-fence info, reference links + definitions, footnotes, raw HTML, nested and task lists, hard breaks, aligned tables, escapes); record what the editor changes or loses when such a block is edited. Losses go into the README's known limits. Crepe's image block appears to overwrite alt text with the image ratio; if the audit confirms it, that feature is turned off and plain images are used;
   - everything runs under the CSP above; bundle size of the two mermaid builds.
   
   If a finding changes the design, I update the design doc and tell you before going on.
3. **Rust tests, then server.** Unit: path guard (`..`, absolute, symlink escape, wrong extension, not-yet-existing file), percent-decoding, token compare. `tests/api.rs` starts the binary with `--no-open` and checks:
   - read, save, 409 on a stale version, create, create over an existing file refused, symlinked note stays a symlink, file mode kept;
   - log / show / patch incl. a renamed file and folio started in a subfolder; commit lands in `git log` with only that file, also for an untracked file, for a repo with zero commits, and with another file already staged;
   - no token → 403, wrong `Host` → 403, traversal → 400, `/raw/` without the `Sec-Fetch` headers → 403, a client that sends headers then stalls does not block the next request.
   
   Then write `main.rs` until green.
4. **JS tests, then pure logic.** `splice.js`: no edit → byte-identical; one block edited → only that block's bytes differ; block added / removed; block moved keeps its bytes; a link-definition line survives edits around it; YAML header untouched. `gitparse.js`: log records incl. a rename; word-diff porcelain → segments.
5. **UI glue:** `main.js`, `style.css`, `index.html`, Vite config (fixed names `app.js` / `app.css`, one chunk, assets inlined), `gz.mjs`.
6. **Build + install:** `npm --prefix web ci && npm --prefix web run build && cargo install --path .` (needs Node 22). README with these commands and the known limits.
7. **Verify** (below), then report the binary size and anything that did not pass.

Commits: one per step, with `[feat]` / `[docs]` prefixes.

## Verification

- `cargo test`, `cargo clippy -- -D warnings`, `npm --prefix web test`.
- `ls -lh ~/.cargo/bin/folio` for the size; `lsof -iTCP -sTCP:LISTEN -P | grep folio` shows `127.0.0.1` only.
- In a **scratch git repo** holding a doc with wide tables and a doc with a mermaid diagram:
  - open a file: tables are editable, mermaid is drawn;
  - change one table cell, save: `git diff --stat` shows that one line and nothing else;
  - drag one block to another place, save: `git diff` shows a pure move;
  - add a YAML header by hand, edit the body, save: header bytes unchanged;
  - timeline lists the commits; an old version opens read-only; show changes; restore, then `git diff` matches that version;
  - commit from the app: `git log -1 --stat` shows the message and only that file;
  - edit the file in another editor, then save in folio: 409 prompt appears.
- `curl` without the token → 403; with `-H 'Host: evil.test'` → 403; `path=../x.md` → 400.
- Browser dev tools: network tab shows no request to anything but `127.0.0.1`; console shows no CSP violation.

The browser checks I will drive myself where the browser tooling allows; anything I could not click through I will list as not verified.

## My calls (say so to flip any)

- **Explicit save, not autosave.** A save rewrites blocks; I want you to see the first few before trusting it. Easy to switch later.
- **Ask before a whole-file reformat**, never do it silently (save rules 4 and 5).
- **Fidelity over image handles:** Crepe's image block (resize, caption) goes off if it damages alt text.
- **History may read a file's older names outside the start folder** (read-only, markdown only), so a moved file keeps its full timeline.
- **No code comments**; shortcuts and limits go in the README's "Known limits".
- **LaTeX off, light theme only, remote images blocked.**
- **Built bundle not committed**, so building needs Node once; running never does.

## Not building (nobody asked)

Rename / delete / move files, image upload or paste, search across files, wiki-links and backlinks, compare two arbitrary commits, rendered (rich) diff, live reload by file watching, dark theme, `--port` flag, cross-compiled binaries for other OSes (the code stays portable; build per machine with `cargo build --release`), mixed CRLF handling (new blocks are written with `\n`).

## What the spike changed (2026-12-06)

These findings replace the matching lines above.

| Finding | Effect |
|---|---|
| `renderPreview(language, content, applyPreview)` exists and mermaid draws under the page policy with no outside request | as designed |
| `preserveSource` is not in Crepe 7.23.1 | `splice.js` stays |
| The small mermaid build only works as a classic script | a fourth embedded file, `/mermaid.js`, loaded the first time a diagram is shown |
| Crepe's image block keeps the alt text (it adds `|ratio` only after a resize) | the image block stays on; its `proxyDomURL` hook points local images at `/raw/` |
| The editor drops link definitions and blank-only paragraphs, so block counts differ | each source block is checked alone to see whether the editor shows it; hidden blocks stay attached to the block before them |
| The editor pads table cells and writes `*` bullets | table padding is turned off and a changed table reuses the original line of every unchanged row; the bullet and rule marks are read from the file |
| A list is one block | editing one item rewrites that list; listed under known limits |
| `tiny_http` reads an unread request body when it answers | a refused request with a body is answered on its own thread, so the main loop never waits |

Measured: page 357 kB + mermaid 822 kB gzipped, release binary 1.6 MB.
