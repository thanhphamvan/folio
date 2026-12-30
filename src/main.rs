use hmac::{Hmac, KeyInit, Mac};
use hpke::{Deserializable, Kem as _, OpModeR, OpModeS, PskBundle, Serializable};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::UNIX_EPOCH;
use tiny_http::{Header, Method, Request, Response, Server};

const INDEX: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/web/dist/index.html.gz"
));
const APP_JS: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/web/dist/app.js.gz"));
const APP_CSS: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/web/dist/app.css.gz"));
const MERMAID_JS: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/web/dist/mermaid.js.gz"
));

const PAGE_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
const MAX_BODY: usize = 10 * 1024 * 1024;
const MARKDOWN: &[&str] = &["md", "markdown"];
const DOCUMENTS: &[&str] = &["md", "markdown", "odcs", "odcs.yaml", "odcs.yml"];
const IMAGES: &[(&str, &str)] = &[
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("svg", "image/svg+xml"),
];
const PORTS: std::ops::RangeInclusive<u16> = 4610..=4621;
const LOG_FORMAT: &str = "--format=%x1e%H%x1f%aI%x1f%an%x1f%s";
const POINT: usize = 65;

type Kem = hpke::kem::DhP256HkdfSha256;
type Kdf = hpke::kdf::HkdfSha256;
type Aead = hpke::aead::AesGcm256;
type PublicKey = <Kem as hpke::Kem>::PublicKey;
type PrivateKey = <Kem as hpke::Kem>::PrivateKey;
type Encapped = <Kem as hpke::Kem>::EncappedKey;

struct App {
    root: PathBuf,
    repo: Option<Repo>,
    token: String,
    hosts: [String; 2],
}

struct Repo {
    top: PathBuf,
    prefix: String,
}

struct Vault {
    private: PrivateKey,
    public: PublicKey,
    keychain: HashMap<String, PublicKey>,
    // shortcut: keeps 65 bytes per message until folio stops, use a time window if one runs for months
    seen: HashSet<Vec<u8>>,
}

struct Reply {
    status: u16,
    kind: &'static str,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

impl Reply {
    fn with(mut self, name: &'static str, value: impl Into<String>) -> Reply {
        self.headers.push((name, value.into()));
        self
    }
}

fn text(status: u16, body: impl Into<Vec<u8>>) -> Reply {
    Reply {
        status,
        kind: "text/plain; charset=utf-8",
        headers: Vec::new(),
        body: body.into(),
    }
}

fn asset(body: &'static [u8], kind: &'static str) -> Reply {
    Reply {
        status: 200,
        kind,
        headers: Vec::new(),
        body: body.to_vec(),
    }
    .with("Content-Encoding", "gzip")
}

fn percent_decode(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = std::str::from_utf8(bytes.get(at + 1..at + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn percent_encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~/".contains(&byte) {
            out.push(byte as char);
        } else {
            out += &format!("%{byte:02X}");
        }
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(raw: &str) -> Option<Vec<u8>> {
    raw.as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

fn param(query: &str, name: &str) -> Option<String> {
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| *key == name)
        .and_then(|(_, value)| percent_decode(value))
}

fn same(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            == 0
}

fn is_revision(rev: &str) -> bool {
    (7..=40).contains(&rev.len())
        && rev
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn has_extension(path: &Path, allowed: &[&str]) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    allowed.iter().any(|ext| {
        name.strip_suffix(ext)
            .is_some_and(|stem| stem.ends_with('.') && stem.len() > 1)
    })
}

fn relative<'a>(raw: &'a str, allowed: &[&str]) -> Option<&'a Path> {
    let path = Path::new(raw);
    let plain = !raw.is_empty()
        && !raw.contains('\0')
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
    (plain && has_extension(path, allowed)).then_some(path)
}

fn existing(root: &Path, raw: &str, allowed: &[&str]) -> Result<PathBuf, Reply> {
    let path = relative(raw, allowed).ok_or_else(|| text(400, "bad path"))?;
    let full = root
        .join(path)
        .canonicalize()
        .map_err(|_| text(404, "no such file"))?;
    if full.starts_with(root) && has_extension(&full, allowed) && full.is_file() {
        Ok(full)
    } else {
        Err(text(400, "bad path"))
    }
}

fn fresh(root: &Path, raw: &str) -> Result<PathBuf, Reply> {
    let path = relative(raw, MARKDOWN).ok_or_else(|| text(400, "bad path"))?;
    let full = root.join(path);
    let folder = full
        .parent()
        .and_then(|p| p.canonicalize().ok())
        .filter(|p| p.starts_with(root));
    match (folder, full.file_name()) {
        (Some(folder), Some(name)) => Ok(folder.join(name)),
        _ => Err(text(400, "the folder does not exist")),
    }
}

fn version(meta: &Metadata) -> String {
    let nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    format!("{nanos}-{}", meta.len())
}

fn git(dir: &Path, literal: bool, args: &[&str]) -> Option<Output> {
    let mut command = Command::new("git");
    command
        .args(["-c", "core.quotepath=off"])
        .args(args)
        .current_dir(dir);
    command.env("GIT_OPTIONAL_LOCKS", "0").stdin(Stdio::null());
    if literal {
        command.env("GIT_LITERAL_PATHSPECS", "1");
    }
    command.output().ok()
}

fn walk(folder: &Path, base: &Path, found: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_dir && !name.starts_with('.') && name != "node_modules" && name != "target" {
            walk(&path, base, found);
        } else if !is_dir
            && has_extension(&path, DOCUMENTS)
            && path.is_file()
            && let Ok(rel) = path.strip_prefix(base)
        {
            found.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

fn files(app: &App) -> Reply {
    let mut names = Vec::new();
    if app.repo.is_some() {
        let listed = git(
            &app.root,
            false,
            &[
                "ls-files",
                "-co",
                "--exclude-standard",
                "-z",
                "--",
                "*.md",
                "*.markdown",
                ":(icase)*.odcs",
                ":(icase)*.odcs.yaml",
                ":(icase)*.odcs.yml",
            ],
        );
        let Some(listed) = listed else {
            return text(500, "git did not run");
        };
        let all = String::from_utf8_lossy(&listed.stdout).into_owned();
        names.extend(
            all.split('\0')
                .filter(|n| has_extension(Path::new(n), DOCUMENTS) && app.root.join(n).is_file())
                .map(String::from),
        );
    } else {
        walk(&app.root, &app.root, &mut names);
    }
    names.sort();
    names.dedup();
    text(200, names.join("\0"))
}

fn read_file(app: &App, raw: &str) -> Reply {
    let path = match existing(&app.root, raw, DOCUMENTS) {
        Ok(path) => path,
        Err(reply) => return reply,
    };
    match (fs::read(&path), fs::metadata(&path)) {
        (Ok(bytes), Ok(meta)) => text(200, bytes).with("X-Version", version(&meta)),
        _ => text(500, "could not read the file"),
    }
}

fn replace(target: &Path, meta: &Metadata, body: &[u8]) -> std::io::Result<()> {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let draft = target.with_file_name(format!(".{name}.folio-tmp"));
    let written = File::create(&draft)
        .and_then(|mut file| file.write_all(body).and_then(|()| file.sync_all()))
        .and_then(|()| fs::set_permissions(&draft, meta.permissions()))
        .and_then(|()| fs::rename(&draft, target));
    if written.is_err() {
        let _ = fs::remove_file(&draft);
    }
    written
}

fn write_file(app: &App, raw: &str, wanted: Option<&str>, body: &[u8]) -> Reply {
    let Some(wanted) = wanted else {
        return text(428, "X-Version is required");
    };
    let target = if wanted == "new" {
        let target = match fresh(&app.root, raw) {
            Ok(target) => target,
            Err(reply) => return reply,
        };
        let made = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target);
        match made.and_then(|mut file| file.write_all(body)) {
            Ok(()) => target,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                return text(409, "the file already exists");
            }
            Err(_) => return text(500, "could not create the file"),
        }
    } else {
        let target = match existing(&app.root, raw, MARKDOWN) {
            Ok(target) => target,
            Err(reply) => return reply,
        };
        let Ok(meta) = fs::metadata(&target) else {
            return text(500, "could not read the file");
        };
        let found = version(&meta);
        if found != wanted {
            return text(409, "the file changed on disk").with("X-Version", found);
        }
        if replace(&target, &meta, body).is_err() {
            return text(500, "could not write the file");
        }
        target
    };
    match fs::metadata(&target) {
        Ok(meta) => text(200, "saved").with("X-Version", version(&meta)),
        Err(_) => text(500, "could not read the file"),
    }
}

fn history(app: &App, route: &str, path: Option<String>, rev: Option<String>) -> Reply {
    let Some(repo) = &app.repo else {
        return text(404, "not a git repository");
    };
    let Some(path) = path.filter(|p| relative(p, DOCUMENTS).is_some()) else {
        return text(400, "bad path");
    };
    if rev.as_deref().is_some_and(|rev| !is_revision(rev)) {
        return text(400, "bad revision");
    }
    let here = format!("{}{path}", repo.prefix);
    let spec = format!("{}:{path}", rev.as_deref().unwrap_or(""));
    let args: Vec<&str> = match (route, rev.as_deref()) {
        ("log", None) => vec!["log", "--follow", "--name-only", LOG_FORMAT, "--", &here],
        ("status", None) => vec!["status", "--porcelain", "--", &here],
        ("patch", None) => vec!["diff", "--word-diff=porcelain", "HEAD", "--", &here],
        ("patch", Some(rev)) => vec![
            "log",
            "-1",
            "-p",
            "--follow",
            "--word-diff=porcelain",
            "--format=",
            rev,
            "--",
            &path,
        ],
        ("show", Some(_)) => vec!["cat-file", "blob", &spec],
        _ => return text(400, "bad request"),
    };
    match git(&repo.top, true, &args) {
        None => text(500, "git did not run"),
        Some(out) if out.status.success() => text(200, out.stdout),
        Some(_) if route == "show" => text(404, "no such version"),
        Some(_) => text(200, ""),
    }
}

fn commit(app: &App, path: Option<String>, body: &[u8]) -> Reply {
    let Some(repo) = &app.repo else {
        return text(404, "not a git repository");
    };
    let Some(path) = path.filter(|p| existing(&app.root, p, MARKDOWN).is_ok()) else {
        return text(400, "bad path");
    };
    let message = String::from_utf8_lossy(body);
    let message = message.trim();
    if message.is_empty() {
        return text(400, "the message is empty");
    }
    let here = format!("{}{path}", repo.prefix);
    let mut said = Vec::new();
    for args in [
        vec!["add", "--", &here],
        vec!["commit", "-m", message, "--only", "--", &here],
    ] {
        let Some(out) = git(&repo.top, true, &args) else {
            return text(500, "git did not run");
        };
        said.extend(out.stdout);
        said.extend(out.stderr);
        if !out.status.success() {
            return text(422, said);
        }
    }
    text(200, said)
}

fn image(app: &App, rest: &str, same_origin_image: bool) -> Reply {
    if !same_origin_image {
        return text(403, "images are for the page only");
    }
    let kinds: Vec<&str> = IMAGES.iter().map(|(ext, _)| *ext).collect();
    let path = match percent_decode(rest)
        .ok_or_else(|| text(400, "bad path"))
        .and_then(|raw| existing(&app.root, &raw, &kinds))
    {
        Ok(path) => path,
        Err(reply) => return reply,
    };
    let kind = IMAGES
        .iter()
        .find(|(ext, _)| has_extension(&path, &[ext]))
        .map_or("application/octet-stream", |(_, kind)| kind);
    match fs::read(&path) {
        Ok(bytes) => Reply {
            status: 200,
            kind,
            headers: Vec::new(),
            body: bytes,
        }
        .with("Content-Security-Policy", "sandbox"),
        Err(_) => text(500, "could not read the image"),
    }
}

fn body(request: &mut Request, consumed: &mut bool) -> Result<Vec<u8>, Reply> {
    let length = request
        .body_length()
        .ok_or_else(|| text(411, "Content-Length is required"))?;
    if length > MAX_BODY {
        return Err(text(413, "the body is too large"));
    }
    let mut bytes = Vec::with_capacity(length);
    let read = request
        .as_reader()
        .take(length as u64)
        .read_to_end(&mut bytes);
    *consumed = true;
    match read {
        Ok(count) if count == length => Ok(bytes),
        _ => Err(text(400, "the body is incomplete")),
    }
}

fn call(
    app: &App,
    method: Method,
    route: &str,
    query: &str,
    wanted: Option<&str>,
    body: impl FnOnce() -> Result<Vec<u8>, Reply>,
) -> Reply {
    let target = param(query, "path");
    match (method, route) {
        (Method::Get, "files") => files(app),
        (Method::Get, "file") => read_file(app, target.as_deref().unwrap_or("")),
        (Method::Put, "file") => match body() {
            Ok(bytes) => write_file(app, target.as_deref().unwrap_or(""), wanted, &bytes),
            Err(reply) => reply,
        },
        (Method::Get, "log" | "status" | "patch" | "show") => {
            history(app, route, target, param(query, "rev"))
        }
        (Method::Post, "commit") => match body() {
            Ok(bytes) => commit(app, target, &bytes),
            Err(reply) => reply,
        },
        _ => text(404, "not found"),
    }
}

fn binary(body: Vec<u8>) -> Reply {
    Reply {
        status: 200,
        kind: "application/octet-stream",
        headers: Vec::new(),
        body,
    }
}

// The token is mixed into every key, so a proxy that swaps the public keys still reads nothing.
fn psk(token: &str) -> PskBundle<'_> {
    PskBundle::new(token.as_bytes(), b"folio token").expect("the token is never empty")
}

fn register(vault: &mut Vault, token: &str, key: Option<String>, proof: Option<String>) -> Reply {
    let key = key.and_then(|key| unhex(&key)).unwrap_or_default();
    let proof = proof.and_then(|proof| unhex(&proof)).unwrap_or_default();
    let mut mac =
        Hmac::<Sha256>::new_from_slice(token.as_bytes()).expect("HMAC takes a key of any length");
    mac.update(&key);
    if mac.verify_slice(&proof).is_err() {
        return text(403, "bad proof");
    }
    let Ok(public) = PublicKey::from_bytes(&key) else {
        return text(400, "not a P-256 public key");
    };
    let id = hex(&Sha256::digest(&key));
    vault.keychain.insert(id.clone(), public);
    binary(vault.public.to_bytes().to_vec()).with("X-Id", id)
}

fn unseal(vault: &Vault, token: &str, id: &str, sealed: &[u8]) -> Option<Vec<u8>> {
    let (point, sealed) = sealed.split_at_checked(POINT)?;
    hpke::single_shot_open::<Aead, Kdf, Kem>(
        &OpModeR::Psk(psk(token)),
        &vault.private,
        &Encapped::from_bytes(point).ok()?,
        b"folio request",
        sealed,
        id.as_bytes(),
    )
    .ok()
}

fn seal(token: &str, client: &PublicKey, asked: &[u8], reply: Reply) -> Reply {
    let version = reply.headers.iter().find(|(name, _)| *name == "X-Version");
    let version = version.map_or("", |(_, value)| value);
    let mut plain = format!("{}\n{}\n{version}\n", reply.status, reply.kind).into_bytes();
    plain.extend(reply.body);
    let sealed = hpke::single_shot_seal::<Aead, Kdf, Kem>(
        &OpModeS::Psk(psk(token)),
        client,
        b"folio reply",
        &plain,
        asked,
    );
    match sealed {
        Ok((point, sealed)) => binary([point.to_bytes().as_slice(), &sealed].concat()),
        Err(_) => text(500, "could not encrypt the answer"),
    }
}

fn unpack(app: &App, plain: &[u8]) -> Option<Reply> {
    let mut parts = plain.splitn(3, |byte| *byte == b'\n');
    let (method, url) = std::str::from_utf8(parts.next()?).ok()?.split_once(' ')?;
    let wanted = std::str::from_utf8(parts.next()?).ok()?;
    let wanted = Some(wanted).filter(|wanted| !wanted.is_empty());
    let body = parts.next()?;
    let (route, query) = url.split_once('?').unwrap_or((url, ""));
    let method: Method = method.parse().ok()?;
    Some(match route.strip_prefix("raw/") {
        Some(rest) if method == Method::Get => image(app, rest, true),
        _ => call(app, method, route, query, wanted, || Ok(body.to_vec())),
    })
}

fn sealed(
    app: &App,
    vault: &mut Vault,
    request: &mut Request,
    id: Option<String>,
    consumed: &mut bool,
) -> Reply {
    let id = id.unwrap_or_default();
    let Some(client) = vault.keychain.get(&id).cloned() else {
        return text(403, "unknown id");
    };
    let message = match body(request, consumed) {
        Ok(message) => message,
        Err(reply) => return reply,
    };
    let Some(plain) = unseal(vault, &app.token, &id, &message) else {
        return text(403, "could not decrypt the message");
    };
    let asked = message[..POINT].to_vec();
    if !vault.seen.insert(asked.clone()) {
        return text(403, "this message was sent before");
    }
    let reply = unpack(app, &plain).unwrap_or_else(|| text(400, "bad message"));
    seal(&app.token, &client, &asked, reply)
}

fn handle(
    app: &App,
    vault: &mut Option<Vault>,
    request: &mut Request,
    consumed: &mut bool,
) -> Reply {
    let header = |name: &str| {
        let found = request
            .headers()
            .iter()
            .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name));
        found.map(|h| h.value.as_str().to_string())
    };
    let host = header("Host");
    let token = header("X-Token");
    let wanted = header("X-Version");
    let (id, key, proof) = (header("X-Id"), header("X-Key"), header("X-Proof"));
    let same_origin_image = vault.is_none()
        && header("Sec-Fetch-Site").as_deref() == Some("same-origin")
        && header("Sec-Fetch-Dest").as_deref() == Some("image");
    // A tunnel has its own host name. With a vault, nothing but the empty page answers without the token.
    if vault.is_none() && !host.is_some_and(|host| app.hosts.contains(&host)) {
        return text(403, "bad host");
    }
    let url = request.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let method = request.method().clone();
    if method == Method::Get {
        match path {
            "/" => {
                let page = asset(INDEX, "text/html; charset=utf-8");
                return match vault {
                    None => page.with("Content-Security-Policy", PAGE_POLICY),
                    // An img address would show the file name to a proxy, so the browser must block it.
                    Some(_) => page.with(
                        "Content-Security-Policy",
                        PAGE_POLICY.replace("img-src 'self'", "img-src"),
                    ),
                };
            }
            "/app.js" => return asset(APP_JS, "text/javascript; charset=utf-8"),
            "/app.css" => return asset(APP_CSS, "text/css; charset=utf-8"),
            "/mermaid.js" => return asset(MERMAID_JS, "text/javascript; charset=utf-8"),
            _ => {}
        }
        if let Some(rest) = path.strip_prefix("/raw/") {
            return image(app, rest, same_origin_image);
        }
    }
    let Some(route) = path.strip_prefix("/api/") else {
        return text(404, "not found");
    };
    if let Some(vault) = vault {
        return match (method, route) {
            (Method::Post, "key") => register(vault, &app.token, key, proof),
            (Method::Post, "sealed") => sealed(app, vault, request, id, consumed),
            _ => text(403, "this folio takes encrypted messages only"),
        };
    }
    if !token.is_some_and(|token| same(token.as_bytes(), app.token.as_bytes())) {
        return text(403, "bad token");
    }
    call(app, method, route, query, wanted.as_deref(), || {
        body(request, consumed)
    })
}

fn respond(request: Request, reply: Reply) {
    let mut response = Response::from_data(reply.body)
        .with_status_code(reply.status)
        .with_chunked_threshold(usize::MAX);
    let fixed = [
        ("Content-Type", reply.kind.to_string()),
        ("X-Content-Type-Options", "nosniff".to_string()),
    ];
    for (name, value) in fixed.into_iter().chain(reply.headers) {
        if let Ok(header) = Header::from_bytes(name.as_bytes(), value.as_bytes()) {
            response.add_header(header);
        }
    }
    let _ = request.respond(response);
}

fn say(line: &str) {
    let _ = writeln!(std::io::stdout(), "folio: {line}");
}

fn open_browser(url: &str) {
    let (program, args): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("open", &[])
    } else if cfg!(target_os = "windows") {
        ("rundll32", &["url.dll,FileProtocolHandler"])
    } else {
        ("xdg-open", &[])
    };
    let _ = Command::new(program)
        .args(args)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn fail(message: &str) -> ! {
    eprintln!("folio: {message}");
    std::process::exit(1)
}

fn repo_of(folder: &Path) -> Option<Repo> {
    let asked = ["rev-parse", "--show-toplevel", "--show-prefix"];
    let out = git(folder, false, &asked).filter(|out| out.status.success())?;
    let said = String::from_utf8(out.stdout).ok()?;
    let mut lines = said.lines();
    let top = PathBuf::from(lines.next()?);
    Some(Repo {
        top,
        prefix: lines.next().unwrap_or("").to_string(),
    })
}

fn place_of(raw: &str) -> (PathBuf, String) {
    let found = Path::new(raw).canonicalize().ok();
    let Some(file) = found.filter(|path| path.is_file() && has_extension(path, DOCUMENTS)) else {
        fail(&format!("{raw} is not an existing Markdown or ODCS file"))
    };
    let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
    let top = repo_of(&folder).and_then(|repo| repo.top.canonicalize().ok());
    let root = top.filter(|top| file.starts_with(top)).unwrap_or(folder);
    let name = file.strip_prefix(&root).unwrap_or(&file).to_string_lossy();
    let name = name.replace('\\', "/");
    (root, name)
}

fn listen() -> (Server, u16) {
    let mut errors = Vec::new();
    for port in PORTS {
        match Server::http(("127.0.0.1", port)) {
            Ok(server) => return (server, port),
            Err(error) => errors.push(format!("  {port}: {error}")),
        }
    }
    let (first, last) = (PORTS.start(), PORTS.end());
    fail(&format!(
        "no port from {first} to {last} is free:\n{}",
        errors.join("\n")
    ))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let quiet = args.iter().any(|arg| arg == "--no-open");
    let encrypt = args.iter().any(|arg| arg == "--encrypt");
    let words: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|arg| !["--no-open", "--encrypt"].contains(arg))
        .collect();
    let (root, file) = match words.as_slice() {
        ["start"] => {
            let here = std::env::current_dir().and_then(|dir| dir.canonicalize());
            let root = here.unwrap_or_else(|_| fail("cannot read the current folder"));
            (root, None)
        }
        ["open", path] => {
            let (root, name) = place_of(path);
            (root, Some(name))
        }
        _ => {
            eprintln!("usage: folio start [--no-open] [--encrypt]");
            eprintln!("       folio open <file> [--no-open] [--encrypt]");
            std::process::exit(2);
        }
    };
    let repo = repo_of(&root);
    let mut random = [0u8; 32];
    if getrandom::fill(&mut random).is_err() {
        fail("the system gave no random bytes for the token");
    }
    let token = hex(&random);
    let (server, port) = listen();
    // The page never sends a token named k, only proof that it has it.
    let name = if encrypt { "k" } else { "t" };
    let mut url = format!("http://127.0.0.1:{port}/#{name}={token}");
    if let Some(name) = &file {
        url += &format!("&f={}", percent_encode(name));
    }
    say(&format!("serving {}", root.display()));
    if repo.is_none() {
        say("not a git repository, so no timeline");
    }
    if encrypt {
        say("messages are encrypted: the page asks for your private key");
    }
    say(&url);
    say("Ctrl+C stops it");
    if !quiet {
        open_browser(&url);
    }
    let app = App {
        root,
        repo,
        token,
        hosts: [format!("127.0.0.1:{port}"), format!("localhost:{port}")],
    };
    let mut vault = encrypt.then(|| {
        let (private, public) = Kem::gen_keypair();
        Vault {
            private,
            public,
            keychain: HashMap::new(),
            seen: HashSet::new(),
        }
    });
    for mut request in server.incoming_requests() {
        let mut consumed = false;
        let reply = handle(&app, &mut vault, &mut request, &mut consumed);
        if consumed || request.body_length().unwrap_or(0) == 0 {
            respond(request, reply);
        } else {
            std::thread::spawn(move || respond(request, reply));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_decoding_reads_utf8_and_rejects_broken_input() {
        assert_eq!(
            percent_decode("ghi%20ch%C3%BA.md").as_deref(),
            Some("ghi chú.md")
        );
        assert_eq!(percent_decode("a+b.md").as_deref(), Some("a+b.md"));
        assert_eq!(percent_decode("a%2"), None);
        assert_eq!(percent_decode("a%zz"), None);
        assert_eq!(percent_decode("%ff"), None);
    }

    #[test]
    fn percent_encoding_keeps_slashes_and_comes_back_whole() {
        let name = "docs/ghi chú+1 & #2=x.md";
        let coded = percent_encode(name);
        assert_eq!(coded, "docs/ghi%20ch%C3%BA%2B1%20%26%20%232%3Dx.md");
        assert_eq!(percent_decode(&coded).as_deref(), Some(name));
    }

    #[test]
    fn param_picks_the_named_value() {
        assert_eq!(
            param("rev=abc&path=docs%2Fa.md", "path").as_deref(),
            Some("docs/a.md")
        );
        assert_eq!(param("rev=abc", "path"), None);
        assert_eq!(param("", "path"), None);
    }

    #[test]
    fn relative_accepts_only_plain_markdown_paths() {
        for good in ["a.md", "docs/a.MD", "docs/sub/b.markdown", "ghi chú.md"] {
            assert!(relative(good, MARKDOWN).is_some(), "{good}");
        }
        for bad in [
            "",
            "/a.md",
            "../a.md",
            "docs/../a.md",
            "./a.md",
            "a.txt",
            "a",
            "a\0.md",
        ] {
            assert!(relative(bad, MARKDOWN).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn revisions_are_hex_only() {
        assert!(is_revision("46a8d2c"));
        assert!(is_revision(&"a".repeat(40)));
        for bad in ["HEAD", "46a8d2", "46A8D2C", "--all", &"a".repeat(41)] {
            assert!(!is_revision(bad), "{bad}");
        }
    }

    #[test]
    fn hex_comes_back_whole_and_rejects_broken_input() {
        assert_eq!(unhex(&hex(&[0, 10, 255])), Some(vec![0, 10, 255]));
        for bad in ["zz", "é", "0g"] {
            assert_eq!(unhex(bad), None, "{bad}");
        }
    }

    #[test]
    fn tokens_compare_whole() {
        assert!(same(b"abcd", b"abcd"));
        assert!(!same(b"abcd", b"abce"));
        assert!(!same(b"abcd", b"abc"));
        assert!(!same(b"", b"a"));
    }
}
