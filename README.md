# folio

![folio in 28 seconds: run folio start, add bullet lines in a table cell, see the changed cells turn green, commit from the page, open an older version, switch to the night theme](docs/intro.gif)

A local, private page editor for the markdown in your git repos. One small binary: `cd` into a folder, run `folio start`, and a browser tab opens where you read and edit markdown as rich blocks (tables, mermaid diagrams), look back through each file's git history, restore an old version, and commit.

Nothing leaves the computer. The server listens on `127.0.0.1` only, every call needs a token made at launch, and the page is not allowed to reach the network. If you put a tunnel in front of it yourself, [`--encrypt`](#encrypted-messages) hides your files from the proxies on the way.

When an LLM writes code, developers still need to check what changed and who it affects. Folio now brings read-only ODCS data contracts into the same local workspace as your project docs and Git history. If a generated change makes a field required, you can trace when the contract changed and check whether existing clients can still send valid data.

## Use

```bash
cd ~/some/repo        # or any subfolder, or a folder that is not a repo
folio start           # prints the address and opens the browser
folio start --no-open # prints the address only
folio start --encrypt # for use through a tunnel: the page asks for your private key

folio open ~/some/repo/docs/plan.md   # from anywhere: opens the browser on that file
folio open contracts/orders.odcs.yaml
```

`folio open <file>` takes an absolute or relative path to a Markdown file (`.md`, `.markdown`) or an ODCS contract (`.odcs`, `.odcs.yaml`, `.odcs.yml`). It serves the file's whole git repo (or just its folder, when it is not in a repo), so the timeline, links to other notes and images work. `--no-open` and `--encrypt` work here too.

**Open Data Contract Standard (ODCS).** Folio previews YAML contracts with `kind: DataContract` and a `schema` list. Each dataset has a table of fields, types, constraints and descriptions. Expand **Source YAML** for the complete contract. If the preview fails, the source opens automatically. You can inspect history and diffs. Contracts are read-only, and the preview does not validate conformance to the standard.

Ctrl+C stops it. The address holds the token, so open the printed link, not just the port. Every `start` or `open` is its own server; nothing runs in the background.

**Ports.** folio listens on the first free port from 4610 to 4621, tried in that order. So after a Ctrl+C the next launch gets the same port back, and a second folio that runs at the same time gets the next one. When all twelve are taken, folio prints the error of each port and stops. The token is new on every launch, so a tab from before the restart needs the newly printed link.

| In the page | Does |
|---|---|
| Left | Markdown files and ODCS contracts in the folder (git-ignored files are left out). **New note** creates one. |
| Middle | The editor. Cmd/Ctrl+S saves. A YAML header at the top of a file shows in its own raw text box. |
| Lists and tables | `-` and a space at the start of a line starts a bullet list. So does **Bullet list** in the small toolbar over selected text, or Cmd/Ctrl+Shift+8; a second press takes the bullet away. In a table cell, one click puts the caret there, Shift+Enter starts a new line, and `-` and a space at the start of a cell line becomes `•`. |
| Green marks | A line that is new or edited since the last commit has a faint green background: a paragraph, a heading, a list item, a table cell, a code block. A commit clears the marks. In an old version, the marks show what that commit changed. For a file git does not know, or outside a repo, the marks show what changed since you opened the file. |
| Right | The file's timeline. It starts closed; **Timeline** in the top bar opens it. Click a commit to see that version; **Show changes**, **Restore this version**, and **Commit this file** live here. |
| Top bar | **Files** and **Timeline** close and open the two side bars. With a bar closed, the page takes its space, so close both to read on the whole window. The sun or moon button switches between the day and the night theme; the first look follows your system setting. A reload keeps these choices. |

## Encrypted messages

HTTPS does not hide your files from a proxy that opens HTTPS traffic, as many company proxies do. With `--encrypt`, the page and folio also encrypt every message between them, so such a proxy sees headers but not file names, text, images, history or commit messages.

**1. Make a key**, once, on the computer where you open the page:

```bash
ssh-keygen -t ecdsa -b 256 -m PKCS8 -f folio-key
```

Type a passphrase when it asks; folio does not take a key without one. This writes `folio-key` (private: you pick this one in the page) and `folio-key.pub` (not needed). All three options matter:

| Option | Why |
|---|---|
| `-t ecdsa` | The usual `ed25519` key can only sign, not encrypt. |
| `-b 256` | The P-256 curve, which every browser has built in. |
| `-m PKCS8` | A file format that a browser can decrypt. The usual OpenSSH format is not one. |

Make a key for folio alone; do not use the one that logs you in to servers.

**2. Start folio** with `folio start --encrypt` and point your tunnel or HTTPS reverse proxy at the port it prints.

**3. Open the link.** Take the printed link and replace `http://127.0.0.1:4610` with the address of the tunnel. Keep everything from `#` on: it is the token, and a browser never sends that part. Pass the link on only by a way the proxy cannot read. Then pick `folio-key` and type its passphrase.

What happens then:

1. The page decrypts the key inside the tab and sends folio only the public half, with proof that it has the token.
2. folio notes `keychain[id] = your public key` and answers with that id and its own public key, which is new on every launch.
3. The page encrypts each request with folio's public key and puts the id in the `X-Id` header. folio encrypts each answer with your public key.

The private key stays in the memory of the tab and is never stored, so a reload asks for it again. The encryption is HPKE ([RFC 9180](https://www.rfc-editor.org/rfc/rfc9180)) with P-256, HKDF-SHA256 and AES-256-GCM. The token is mixed into every message, so a proxy that swaps the public keys still reads nothing, and a recorded request does not work a second time.

What it does not hide or stop:

- A proxy still sees the address, the id, the public keys, and the time and size of each message.
- A proxy that rewrites the page itself (`app.js`) can read everything. No web page can defend against that; an SSH tunnel (`ssh -L 4610:127.0.0.1:4610 host`) can.
- Clicking a link to another file inside a note sends that file's name in the clear.
- Software on your computer, or in the browser, sees what you see.

Check that the rules of your organization allow this before you use it on their network.

## Install a release build

Each [release](https://github.com/thanhphamvan/folio/releases) has one archive per machine. The archive holds the one binary; put it in any folder on your `PATH`. Running needs only that binary and git.

| Machine | File |
|---|---|
| macOS, Apple Silicon | `folio-macos-arm64.tar.gz` |
| macOS, Intel | `folio-macos-x86_64.tar.gz` |
| Linux, x86-64 | `folio-linux-x86_64.tar.gz` |
| Linux, 64-bit ARM | `folio-linux-arm64.tar.gz` |
| Windows, x86-64 | `folio-windows-x86_64.zip` |
| Windows, 64-bit ARM | `folio-windows-arm64.zip` |

```bash
curl -LO https://github.com/thanhphamvan/folio/releases/latest/download/folio-macos-arm64.tar.gz
curl -LO https://github.com/thanhphamvan/folio/releases/latest/download/SHA256SUMS.txt
shasum -a 256 --ignore-missing -c SHA256SUMS.txt   # on Linux: sha256sum --ignore-missing -c SHA256SUMS.txt
tar -xzf folio-macos-arm64.tar.gz
mv folio ~/.local/bin/                             # or any folder on your PATH
```

The Linux builds are static, so they do not depend on the distro's libc. On macOS, a file that a browser downloaded is held back until you run `xattr -d com.apple.quarantine folio`; `curl` does not mark it.

## Build and install

Needs cargo, Node 22 and git. Running needs only the binary and git.

```bash
git clone https://github.com/thanhphamvan/folio.git && cd folio
npm --prefix web ci
npm --prefix web run build     # writes web/dist/*.gz, which the binary embeds
cargo install --path .         # puts folio in ~/.cargo/bin
```

The built page is not committed, so run the web build before any `cargo build`. The release binary is about 1.8 MB.

## Tests

```bash
cargo test                     # path guard, token, and the API against temp git repos
cargo clippy --all-targets -- -D warnings
npm --prefix web test          # block-level save, git output parsing, new lines in table cells, encrypted messages
```

## Releases

CI (`.github/workflows/ci.yml`) runs the tests on Linux and then builds the six targets. Each build that its runner can run must start, serve the page and list the files. A tag that starts with `v` also publishes a release: the six archives, `SHA256SUMS.txt`, and notes that name the commit and list the changes since the tag before.

```bash
git tag v1.0.0 && git push origin v1.0.0
```

## How a save works

A WYSIWYG editor normally rewrites the whole file in its own style, which fills `git diff` with noise. folio saves block by block instead:

1. A block you did not change keeps its exact bytes, also when you drag it somewhere else.
2. Text the editor does not show (link definitions such as `[id]: https://…`) is never dropped.
3. Only changed or new blocks are written in the editor's style. In a changed table, only the changed rows are.
4. If folio cannot line a file up with the editor block by block, the file opens read-only and says why. "Edit anyway" means a save rewrites the whole file.
5. Before writing, the result is read back and must give the same page as the editor shows. If it does not, folio asks before it writes the editor's whole output.

A save is refused when the file changed on disk after you opened it; you then choose which version to keep. Restore writes the old version byte for byte and commits nothing.

## Known limits

- **A list is one block.** Editing one item rewrites that list in the editor's style (the file's own bullet mark is kept).
- **An edited block takes the editor's style:** `===` headings become `#`, `~~~` and indented code become ```` ``` ````, a two-space line break becomes a backslash, some `*` and `[` get a backslash, entities such as `&copy;` become the character, and reference links in that paragraph become inline links.
- **A table cell holds no real list and no real new line**, because a markdown table row is one line. A new line in a cell is saved as `<br>` and a bullet as the character `•`: `• one<br>• two`. `<br/>` and `<br />` are read as a new line too and become `<br>` when their row is edited. A new line at the end of a cell is not saved. Outside a table, `<br>` stays text.
- **An edited code block loses what follows the language** on its fence line (`js title="x"` becomes `js`).
- **Resizing an image** writes the size into its alt text (`alt|0.75`).
- **A file that starts with a `---` rule** and has a second `---` line is read as having a YAML header.
- **Green marks show what is there, not what is gone:** a removed line leaves no mark, a moved line is marked where it lands, an edited code block or diagram is marked as a whole, and a change in the YAML header is not marked.
- **Remote images stay blank**, because the page may not reach the network. Images inside the folder are shown.
- **Math is not rendered**; it stays as text and is saved unchanged.
- **Diagrams** use the small mermaid build: no mindmap or architecture diagrams. In the dark theme a diagram is the light drawing with its colours inverted.
- **The page needs Chrome 105, Safari 15.4, Firefox 121 or later**, because it uses the CSS `:has()`.
- **New blocks are written with `\n`**, also in a file that uses `\r\n`.
- **The changed-on-disk check** compares time and size. On a disk with one-second timestamps, a same-size change in the same second is not seen.
- **A local program** (not a web page) that sends a request with a huge `Content-Length` can stop the server.
- **Used daily on macOS only.** CI runs the test suite on Linux x86-64. On Windows it checks only that the binary starts, serves the page and lists the files.
- **`--encrypt` needs `https://` or localhost**, because browsers allow encryption only there.
- **Not built:** rename, delete or move a file; image upload; search; wiki-links; compare two arbitrary commits; a `--port` flag.

## Layout

| Path | Holds |
|---|---|
| `src/main.rs` | the CLI and the server: routes, path guard, git calls |
| `tests/api.rs` | starts the real binary against temp git repos |
| `web/src/main.js` | the page: file tree, editor, timeline |
| `web/src/odcs.js` | reads ODCS contracts and displays schema tables |
| `web/src/splice.js` | the block-level save |
| `web/src/gitparse.js` | reads `git log` and word-diff output |
| `web/src/sealed.js` | `--encrypt`: reads the private key, encrypts and decrypts messages |
| `web/src/cells.js` | new lines in table cells: `<br>` in and out |
| `.github/workflows/ci.yml` | CI: the tests, the six builds, and the release on a `v*` tag |
| `docs/superpowers/specs/` | the design |
| `docs/intro.gif` | the intro at the top of this page |

## License

MIT, see [LICENSE](LICENSE).

A built binary embeds Milkdown, mermaid and their dependencies, which carry their own licenses (MIT and similar). Keep those notices if you pass a built binary on.
