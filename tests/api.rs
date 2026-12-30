use hmac::{Hmac, KeyInit, Mac};
use hpke::aead::AesGcm256;
use hpke::kdf::HkdfSha256;
use hpke::kem::DhP256HkdfSha256;
use hpke::{Deserializable, Kem, OpModeR, OpModeS, PskBundle, Serializable};
use sha2::Sha256;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

const PORTS: RangeInclusive<u16> = 4610..=4621;
const START: [&str; 2] = ["start", "--no-open"];

static NEXT: AtomicU32 = AtomicU32::new(0);
static TURN: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Dir(PathBuf);

impl Dir {
    fn plain() -> Dir {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!("folio-test-{}-{n}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Dir(path.canonicalize().unwrap())
    }

    fn repo() -> Dir {
        let dir = Dir::plain();
        dir.git(&["init", "-q", "-b", "main"]);
        for (key, value) in [
            ("user.name", "Test"),
            ("user.email", "test@example.com"),
            ("commit.gpgsign", "false"),
            ("core.hooksPath", "/dev/null"),
        ] {
            dir.git(&["config", key, value]);
        }
        dir
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).unwrap()
    }

    fn commit_all(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
        self.git(&["rev-parse", "HEAD"]).trim().to_string()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Reply {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Reply {
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name)
                .then(|| value.trim().to_string())
        })
    }

    fn text(&self) -> String {
        String::from_utf8(self.body.clone()).unwrap()
    }
}

struct Folio {
    child: Child,
    port: u16,
    token: String,
    link: String,
    turn: Option<MutexGuard<'static, ()>>,
}

impl Folio {
    fn start(dir: &Path) -> Folio {
        Folio::run(dir, &START, None)
    }

    fn run(dir: &Path, args: &[&str], tools: Option<&Path>) -> Folio {
        let turn = turn();
        let mut folio = Folio::spawn(dir, args, tools);
        folio.turn = Some(turn);
        folio
    }

    fn spawn(dir: &Path, args: &[&str], tools: Option<&Path>) -> Folio {
        let mut command = Command::new(env!("CARGO_BIN_EXE_folio"));
        command.args(args).current_dir(dir).stdout(Stdio::piped());
        if let Some(tools) = tools {
            let rest = std::env::var("PATH").unwrap_or_default();
            command.env("PATH", format!("{}:{rest}", tools.display()));
        }
        let mut child = command.spawn().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let link = lines
            .find_map(|line| {
                let line = line.unwrap();
                line.find("http://127.0.0.1:")
                    .map(|at| line[at..].trim().to_string())
            })
            .expect("folio printed no url");
        let rest = link.strip_prefix("http://127.0.0.1:").unwrap();
        let (port, tail) = rest.split_once("/#").unwrap();
        let tail = &tail[2..];
        Folio {
            child,
            port: port.parse().unwrap(),
            token: tail.split('&').next().unwrap().to_string(),
            link,
            turn: None,
        }
    }

    fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Reply {
        let mut request = format!(
            "{method} {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n",
            body.len()
        );
        if !headers
            .iter()
            .any(|(key, _)| key.eq_ignore_ascii_case("host"))
        {
            request += &format!("Host: 127.0.0.1:{}\r\n", self.port);
        }
        for (key, value) in headers {
            request += &format!("{key}: {value}\r\n");
        }
        request += "\r\n";
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        stream.write_all(body).unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).unwrap();
        let split = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("no header end");
        let head = String::from_utf8(raw[..split].to_vec()).unwrap();
        let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
        Reply {
            status,
            head,
            body: raw[split + 4..].to_vec(),
        }
    }

    fn call(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Reply {
        let mut all = vec![("X-Token", self.token.as_str())];
        all.extend_from_slice(headers);
        self.send(method, path, &all, body)
    }

    fn get(&self, path: &str) -> Reply {
        self.call("GET", path, &[], b"")
    }
}

impl Drop for Folio {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.turn.take();
    }
}

#[test]
fn serves_the_page_with_its_policy() {
    let dir = Dir::plain();
    let folio = Folio::start(&dir.0);
    let page = folio.send("GET", "/", &[], b"");
    assert_eq!(page.status, 200);
    assert_eq!(page.header("Content-Encoding").as_deref(), Some("gzip"));
    assert!(
        page.header("Content-Security-Policy")
            .unwrap()
            .contains("default-src 'none'")
    );
    for asset in ["/app.js", "/app.css", "/mermaid.js"] {
        assert_eq!(folio.send("GET", asset, &[], b"").status, 200, "{asset}");
    }
    assert_eq!(folio.send("GET", "/nothing", &[], b"").status, 404);
}

#[test]
fn reads_saves_and_detects_a_stale_version() {
    let dir = Dir::repo();
    dir.write("ghi chú.md", "# one\n");
    dir.write("sub/deep.md", "deep\n");
    dir.write("skip.txt", "no\n");
    dir.commit_all("first");
    let folio = Folio::start(&dir.0);

    let files = folio.get("/api/files").text();
    let names: Vec<&str> = files.split('\0').collect();
    assert_eq!(names, ["ghi chú.md", "sub/deep.md"]);

    let path = "/api/file?path=ghi%20ch%C3%BA.md";
    let first = folio.get(path);
    assert_eq!(first.status, 200);
    assert_eq!(first.text(), "# one\n");
    let version = first.header("X-Version").unwrap();

    assert_eq!(folio.call("PUT", path, &[], b"# no version\n").status, 428);

    let saved = folio.call(
        "PUT",
        path,
        &[("X-Version", &version)],
        "# hai ✓\n".as_bytes(),
    );
    assert_eq!(saved.status, 200);
    assert_eq!(dir.read("ghi chú.md"), "# hai ✓\n");
    assert_ne!(saved.header("X-Version").unwrap(), version);

    let stale = folio.call("PUT", path, &[("X-Version", &version)], b"# lost\n");
    assert_eq!(stale.status, 409);
    assert_eq!(stale.header("X-Version"), saved.header("X-Version"));
    assert_eq!(dir.read("ghi chú.md"), "# hai ✓\n");

    let log = folio.get("/api/log?path=ghi%20ch%C3%BA.md").text();
    assert!(log.contains("ghi chú.md"), "{log:?}");
}

#[test]
fn creates_a_note_but_never_over_an_existing_one() {
    let dir = Dir::repo();
    dir.write("a.md", "kept\n");
    let folio = Folio::start(&dir.0);

    let made = folio.call(
        "PUT",
        "/api/file?path=b.md",
        &[("X-Version", "new")],
        b"# b\n",
    );
    assert_eq!(made.status, 200);
    assert_eq!(dir.read("b.md"), "# b\n");
    assert!(folio.get("/api/files").text().contains("b.md"));

    assert_eq!(
        folio
            .call(
                "PUT",
                "/api/file?path=a.md",
                &[("X-Version", "new")],
                b"gone\n"
            )
            .status,
        409
    );
    assert_eq!(dir.read("a.md"), "kept\n");

    assert_eq!(
        folio
            .call(
                "PUT",
                "/api/file?path=no/c.md",
                &[("X-Version", "new")],
                b"x\n"
            )
            .status,
        400
    );
}

#[cfg(unix)]
#[test]
fn keeps_a_symlink_and_the_file_mode() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Dir::repo();
    dir.write("real.md", "old\n");
    fs::set_permissions(dir.0.join("real.md"), fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink("real.md", dir.0.join("link.md")).unwrap();
    let folio = Folio::start(&dir.0);

    let version = folio
        .get("/api/file?path=link.md")
        .header("X-Version")
        .unwrap();
    assert_eq!(
        folio
            .call(
                "PUT",
                "/api/file?path=link.md",
                &[("X-Version", &version)],
                b"new\n"
            )
            .status,
        200
    );

    assert!(
        fs::symlink_metadata(dir.0.join("link.md"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(dir.read("real.md"), "new\n");
    assert_eq!(
        fs::metadata(dir.0.join("real.md"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

#[test]
fn history_follows_a_rename_when_started_in_a_subfolder() {
    let dir = Dir::repo();
    dir.write("docs/old.md", "one\n");
    let first = dir.commit_all("first");
    dir.write("docs/old.md", "one\ntwo\n");
    let second = dir.commit_all("second");
    dir.git(&["mv", "docs/old.md", "docs/new.md"]);
    dir.commit_all("moved");
    dir.write("docs/new.md", "one\ntwo\nthree\n");
    let fourth = dir.commit_all("fourth");
    let folio = Folio::start(&dir.0.join("docs"));

    assert_eq!(folio.get("/api/files").text(), "new.md");

    let log = folio.get("/api/log?path=new.md").text();
    let records: Vec<&str> = log.split('\x1e').filter(|r| !r.trim().is_empty()).collect();
    assert_eq!(records.len(), 4, "{log:?}");
    assert!(records[0].starts_with(&fourth) && records[0].contains("\x1ffourth"));
    assert!(records[0].trim_end().ends_with("docs/new.md"));
    assert!(records[3].starts_with(&first) && records[3].trim_end().ends_with("docs/old.md"));

    let shown = folio.get(&format!("/api/show?rev={first}&path=docs/old.md"));
    assert_eq!((shown.status, shown.text().as_str()), (200, "one\n"));

    let patch = folio
        .get(&format!("/api/patch?rev={second}&path=docs/old.md"))
        .text();
    assert!(patch.contains("\n+two"), "{patch:?}");

    assert_eq!(folio.get("/api/status?path=new.md").text().trim(), "");
    assert_eq!(folio.get("/api/patch?path=new.md").text().trim(), "");
    dir.write("docs/new.md", "one\ntwo\nthree\nfour\n");
    assert!(
        folio
            .get("/api/status?path=new.md")
            .text()
            .starts_with(" M")
    );
    assert!(
        folio
            .get("/api/patch?path=new.md")
            .text()
            .contains("\n+four")
    );

    assert_eq!(folio.get("/api/show?rev=HEAD&path=docs/new.md").status, 400);
    assert_eq!(
        folio
            .get(&format!("/api/show?rev={first}&path=../x.md"))
            .status,
        400
    );
}

#[test]
fn commits_only_the_named_file() {
    let dir = Dir::repo();
    dir.write("a.md", "a\n");
    dir.write("b.md", "b\n");
    dir.commit_all("first");
    dir.write("a.md", "a2\n");
    dir.write("b.md", "b2\n");
    dir.git(&["add", "b.md"]);
    let folio = Folio::start(&dir.0);

    assert_eq!(
        folio
            .call("POST", "/api/commit?path=a.md", &[], b"  \n")
            .status,
        400
    );

    let done = folio.call("POST", "/api/commit?path=a.md", &[], "Sửa a".as_bytes());
    assert_eq!(done.status, 200, "{}", done.text());
    assert_eq!(
        dir.git(&["log", "-1", "--format=%s", "--name-only"]).trim(),
        "Sửa a\n\na.md"
    );
    assert_eq!(dir.git(&["status", "--porcelain"]).trim_end(), "M  b.md");

    let nothing = folio.call("POST", "/api/commit?path=a.md", &[], b"again");
    assert_eq!(nothing.status, 422);
}

#[test]
fn commits_a_new_file_in_a_repo_without_commits() {
    let dir = Dir::repo();
    dir.write("a.md", "a\n");
    dir.write("c.md", "c\n");
    let folio = Folio::start(&dir.0);

    assert_eq!(folio.get("/api/log?path=a.md").text(), "");
    assert_eq!(folio.get("/api/patch?path=a.md").text(), "");
    assert!(folio.get("/api/status?path=a.md").text().starts_with("??"));

    let done = folio.call("POST", "/api/commit?path=a.md", &[], b"first note");
    assert_eq!(done.status, 200, "{}", done.text());
    assert_eq!(
        dir.git(&["log", "--format=%s", "--name-only"]).trim(),
        "first note\n\na.md"
    );
    assert!(dir.git(&["status", "--porcelain"]).contains("?? c.md"));
}

#[test]
fn lists_markdown_outside_a_repo() {
    let dir = Dir::plain();
    dir.write("a.md", "a\n");
    dir.write("deep/b.markdown", "b\n");
    dir.write("node_modules/x/c.md", "c\n");
    dir.write(".hidden/d.md", "d\n");
    dir.write("e.txt", "e\n");
    let folio = Folio::start(&dir.0);

    let files = folio.get("/api/files").text();
    assert_eq!(
        files.split('\0').collect::<Vec<_>>(),
        ["a.md", "deep/b.markdown"]
    );
    assert_eq!(folio.get("/api/status?path=a.md").status, 404);
    assert_eq!(folio.get("/api/log?path=a.md").status, 404);
}

#[test]
fn refuses_strangers_and_escapes() {
    let outside = Dir::plain();
    outside.write("secret.md", "secret\n");
    let dir = Dir::repo();
    dir.write("a.md", "a\n");
    dir.write("pic.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"/>");
    dir.write("Cargo.toml", "x\n");
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.0.join("secret.md"), dir.0.join("out.md")).unwrap();
    let folio = Folio::start(&dir.0);

    assert_eq!(folio.send("GET", "/api/files", &[], b"").status, 403);
    assert_eq!(
        folio
            .send("GET", "/api/files", &[("X-Token", "0000")], b"")
            .status,
        403
    );
    assert_eq!(
        folio
            .call("GET", "/api/files", &[("Host", "evil.test")], b"")
            .status,
        403
    );
    assert_eq!(
        folio.send("GET", "/", &[("Host", "evil.test")], b"").status,
        403
    );

    for path in ["../a.md", "/etc/passwd.md", "Cargo.toml", "a.md%00.md", ""] {
        assert_eq!(
            folio.get(&format!("/api/file?path={path}")).status,
            400,
            "{path}"
        );
    }
    #[cfg(unix)]
    assert_eq!(folio.get("/api/file?path=out.md").status, 400);
    assert_eq!(
        folio
            .call(
                "PUT",
                "/api/file?path=../b.md",
                &[("X-Version", "new")],
                b"x"
            )
            .status,
        400
    );
    assert_eq!(
        folio
            .call("PUT", "/api/file?path=b.txt", &[("X-Version", "new")], b"x")
            .status,
        400
    );

    assert_eq!(folio.send("GET", "/raw/pic.svg", &[], b"").status, 403);
    let fetch = [
        ("Sec-Fetch-Site", "same-origin"),
        ("Sec-Fetch-Dest", "image"),
    ];
    let image = folio.send("GET", "/raw/pic.svg", &fetch, b"");
    assert_eq!(image.status, 200);
    assert_eq!(
        image.header("Content-Type").as_deref(),
        Some("image/svg+xml")
    );
    assert_eq!(
        image.header("X-Content-Type-Options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(
        image.header("Content-Security-Policy").as_deref(),
        Some("sandbox")
    );
    assert_eq!(folio.send("GET", "/raw/a.md", &fetch, b"").status, 400);
    assert_eq!(
        folio.send("GET", "/raw/../pic.svg", &fetch, b"").status,
        400
    );
}

#[test]
fn a_stalled_or_oversized_request_does_not_block_the_next_one() {
    let dir = Dir::repo();
    dir.write("a.md", "a\n");
    let folio = Folio::start(&dir.0);

    let mut stalled = TcpStream::connect(("127.0.0.1", folio.port)).unwrap();
    let head = format!(
        "PUT /api/file?path=a.md HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Length: 1000\r\n\r\n",
        folio.port
    );
    stalled.write_all(head.as_bytes()).unwrap();
    std::thread::sleep(Duration::from_millis(200));

    assert_eq!(folio.get("/api/file?path=a.md").status, 200);

    let mut big = TcpStream::connect(("127.0.0.1", folio.port)).unwrap();
    let head = format!(
        "PUT /api/file?path=a.md HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Token: {}\r\nX-Version: new\r\nContent-Length: 99999999\r\n\r\n",
        folio.port, folio.token
    );
    big.write_all(head.as_bytes()).unwrap();
    big.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut answer = [0u8; 12];
    big.read_exact(&mut answer).unwrap();
    assert_eq!(&answer, b"HTTP/1.1 413");

    assert_eq!(folio.get("/api/file?path=a.md").status, 200);
    drop(stalled);
}

#[test]
fn open_serves_the_repo_of_the_file_and_points_the_page_at_it() {
    let dir = Dir::repo();
    dir.write("docs/ghi chú+1.md", "# hi\n");
    dir.write("README.md", "top\n");
    dir.commit_all("first");
    let elsewhere = Dir::plain();
    let file = dir.0.join("docs/ghi chú+1.md");
    let args = ["open", file.to_str().unwrap(), "--no-open"];
    let folio = Folio::run(&elsewhere.0, &args, None);

    let name = "docs/ghi%20ch%C3%BA%2B1.md";
    assert!(
        folio.link.ends_with(&format!("&f={name}")),
        "{}",
        folio.link
    );
    assert_eq!(
        folio.get("/api/files").text(),
        "README.md\0docs/ghi chú+1.md"
    );
    assert_eq!(
        folio.get(&format!("/api/file?path={name}")).text(),
        "# hi\n"
    );
    let log = folio.get(&format!("/api/log?path={name}")).text();
    assert!(log.contains("\x1ffirst"), "{log:?}");
}

#[test]
fn open_outside_a_repo_serves_the_folder_of_the_file() {
    let dir = Dir::plain();
    dir.write("notes/a.md", "a\n");
    dir.write("other.md", "o\n");
    let folio = Folio::run(&dir.0, &["open", "notes/a.md", "--no-open"], None);

    assert!(folio.link.ends_with("&f=a.md"), "{}", folio.link);
    assert_eq!(folio.get("/api/files").text(), "a.md");
    assert_eq!(folio.get("/api/file?path=a.md").text(), "a\n");
}

#[test]
fn open_refuses_what_is_not_a_markdown_file() {
    let dir = Dir::plain();
    dir.write("a.txt", "x\n");
    dir.write("a.md", "a\n");
    dir.write("folder.md/inside.txt", "x\n");
    let cases: [&[&str]; 6] = [
        &["open", "missing.md"],
        &["open", "a.txt"],
        &["open", "folder.md"],
        &["open"],
        &["open", "a.md", "a.md"],
        &["nothing"],
    ];
    for args in cases {
        let out = Command::new(env!("CARGO_BIN_EXE_folio"))
            .args(args)
            .arg("--no-open")
            .current_dir(&dir.0)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{args:?}");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains("folio"), "{args:?}: {said}");
    }
}

#[cfg(unix)]
#[test]
fn open_hands_its_address_to_the_browser_opener() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Dir::plain();
    dir.write("a b.md", "a\n");
    let tools = Dir::plain();
    let seen = tools.0.join("seen.txt");
    for name in ["open", "xdg-open"] {
        let script = tools.0.join(name);
        let text = format!("#!/bin/sh\nprintf '%s' \"$1\" > '{}'\n", seen.display());
        fs::write(&script, text).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let folio = Folio::run(&dir.0, &["open", "a b.md"], Some(&tools.0));

    for _ in 0..40 {
        if fs::read_to_string(&seen).is_ok_and(|text| !text.is_empty()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(folio.link.ends_with("&f=a%20b.md"), "{}", folio.link);
    assert_eq!(fs::read_to_string(&seen).unwrap(), folio.link);
    assert_eq!(folio.get("/api/file?path=a%20b.md").status, 200);
}

#[test]
fn a_second_folio_takes_the_next_port_and_a_restart_gets_its_port_back() {
    let _turn = turn();
    let dir = Dir::plain();
    dir.write("a.md", "a\n");
    let first = Folio::spawn(&dir.0, &START, None);
    let second = Folio::spawn(&dir.0, &START, None);
    assert!(PORTS.contains(&first.port), "{}", first.port);
    assert!(PORTS.contains(&second.port), "{}", second.port);
    assert!(second.port > first.port, "{} {}", first.port, second.port);
    assert_eq!(first.get("/api/file?path=a.md").text(), "a\n");
    assert_eq!(second.get("/api/file?path=a.md").text(), "a\n");

    let port = first.port;
    let mut tab = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(tab, "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").unwrap();
    let mut status = [0u8; 15];
    tab.read_exact(&mut status).unwrap();
    assert_eq!(&status, b"HTTP/1.1 200 OK");
    drop(first);
    let again = Folio::spawn(&dir.0, &START, None);
    assert_eq!(again.port, port);
    assert_eq!(again.get("/api/file?path=a.md").text(), "a\n");
    drop(tab);
}

#[test]
fn keeps_serving_when_nobody_reads_what_it_prints() {
    let _turn = turn();
    let dir = Dir::plain();
    let mut child = Command::new(env!("CARGO_BIN_EXE_folio"))
        .args(START)
        .current_dir(&dir.0)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let up = || TcpStream::connect(("127.0.0.1", *PORTS.start())).is_ok();
    let started = (0..50).any(|_| {
        std::thread::sleep(Duration::from_millis(100));
        up()
    });
    std::thread::sleep(Duration::from_millis(300));
    let alive = child.try_wait().unwrap().is_none() && up();
    let _ = child.kill();
    let _ = child.wait();
    assert!(started && alive, "started {started}, alive {alive}");
}

#[test]
fn with_every_port_taken_folio_names_each_one_and_stops() {
    let _turn = turn();
    let dir = Dir::plain();
    let held: Vec<TcpListener> = PORTS
        .filter_map(|port| TcpListener::bind(("127.0.0.1", port)).ok())
        .collect();
    let out = Command::new(env!("CARGO_BIN_EXE_folio"))
        .args(START)
        .current_dir(&dir.0)
        .output()
        .unwrap();
    drop(held);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("no port from 4610 to 4621 is free"), "{said}");
    for port in PORTS {
        assert!(said.contains(&format!("  {port}: ")), "{port} in {said}");
    }
}

#[test]
fn opens_contracts_with_read_only_history() {
    let dir = Dir::repo();
    let yaml = "kind: DataContract\nschema: []\n";
    dir.write("data/orders.odcs.yaml", yaml);
    dir.write("other.yaml", "private");
    dir.write("a.odcs", yaml);
    dir.write("b.ODCS.YML", yaml);
    let sha = dir.commit_all("contract");
    let folio = Folio::run(
        &dir.0,
        &["open", "data/orders.odcs.yaml", "--no-open"],
        None,
    );
    assert_eq!(
        folio.get("/api/files").text(),
        "a.odcs\0b.ODCS.YML\0data/orders.odcs.yaml"
    );
    assert_eq!(folio.get("/api/file?path=other.yaml").status, 400);
    let path = "/api/file?path=data/orders.odcs.yaml";
    let file = folio.get(path);
    assert_eq!(file.text(), yaml);
    assert_eq!(
        folio
            .get(&format!("/api/show?rev={sha}&path=data/orders.odcs.yaml"))
            .text(),
        yaml
    );
    let version = file.header("X-Version").unwrap();
    assert_eq!(
        folio
            .call("PUT", path, &[("X-Version", &version)], b"oops")
            .status,
        400
    );
    assert_eq!(
        folio
            .call(
                "POST",
                "/api/commit?path=data/orders.odcs.yaml",
                &[],
                b"oops"
            )
            .status,
        400
    );
    assert_eq!(dir.read("data/orders.odcs.yaml"), yaml);
}

type Public = <DhP256HkdfSha256 as Kem>::PublicKey;
type Private = <DhP256HkdfSha256 as Kem>::PrivateKey;
type Encapped = <DhP256HkdfSha256 as Kem>::EncappedKey;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

struct Client<'a> {
    folio: &'a Folio,
    private: Private,
    id: String,
    server: Public,
}

impl Client<'_> {
    fn new(folio: &Folio) -> Client<'_> {
        let (private, public) = DhP256HkdfSha256::gen_keypair();
        let point = public.to_bytes();
        let hello = Client::register(folio, &folio.token, &point);
        assert_eq!(hello.status, 200);
        Client {
            folio,
            private,
            id: hello.header("X-Id").unwrap(),
            server: Public::from_bytes(&hello.body).unwrap(),
        }
    }

    fn register(folio: &Folio, token: &str, point: &[u8]) -> Reply {
        let mut mac = Hmac::<Sha256>::new_from_slice(token.as_bytes()).unwrap();
        mac.update(point);
        let proof = hex(&mac.finalize().into_bytes());
        let headers = [("X-Key", hex(point)), ("X-Proof", proof)];
        let headers = headers
            .each_ref()
            .map(|(name, value)| (*name, value.as_str()));
        folio.send("POST", "/api/key", &headers, b"")
    }

    fn psk(&self) -> PskBundle<'_> {
        PskBundle::new(self.folio.token.as_bytes(), b"folio token").unwrap()
    }

    fn seal(&self, plain: &[u8]) -> Vec<u8> {
        let (point, sealed) = hpke::single_shot_seal::<AesGcm256, HkdfSha256, DhP256HkdfSha256>(
            &OpModeS::Psk(self.psk()),
            &self.server,
            b"folio request",
            plain,
            self.id.as_bytes(),
        )
        .unwrap();
        [point.to_bytes().as_slice(), &sealed].concat()
    }

    fn post(&self, message: &[u8]) -> Reply {
        let headers = [("X-Id", self.id.as_str())];
        self.folio.send("POST", "/api/sealed", &headers, message)
    }

    fn call(&self, plain: &str) -> (String, Vec<u8>) {
        let message = self.seal(plain.as_bytes());
        let reply = self.post(&message);
        assert_eq!(reply.status, 200, "{plain}");
        let (point, sealed) = reply.body.split_at(65);
        let plain = hpke::single_shot_open::<AesGcm256, HkdfSha256, DhP256HkdfSha256>(
            &OpModeR::Psk(self.psk()),
            &self.private,
            &Encapped::from_bytes(point).unwrap(),
            b"folio reply",
            sealed,
            &message[..65],
        )
        .unwrap();
        let mut parts = plain.splitn(4, |byte| *byte == b'\n');
        let mut line = || String::from_utf8(parts.next().unwrap().to_vec()).unwrap();
        let head = [line(), line(), line()].join("|");
        (head, parts.next().unwrap().to_vec())
    }
}

#[test]
fn encrypted_messages_read_save_and_commit() {
    let dir = Dir::repo();
    dir.write("ghi chú.md", "# one\n");
    dir.write("pic.svg", "<svg/>");
    dir.commit_all("first");
    let folio = Folio::run(&dir.0, &["start", "--no-open", "--encrypt"], None);
    assert!(folio.link.contains("/#k="), "{}", folio.link);
    let client = Client::new(&folio);

    let plain = "200|text/plain; charset=utf-8|";
    let (head, files) = client.call("GET files\n\n");
    assert_eq!(
        (head.as_str(), files.as_slice()),
        (plain, "ghi chú.md".as_bytes())
    );
    let path = "file?path=ghi%20ch%C3%BA.md";
    let (head, body) = client.call(&format!("GET {path}\n\n"));
    assert_eq!(body, b"# one\n");
    let version = head.strip_prefix(plain).unwrap();
    let (head, _) = client.call(&format!("PUT {path}\n{version}\n# two\n\nmore\n"));
    assert!(head.starts_with(plain), "{head}");
    assert_eq!(dir.read("ghi chú.md"), "# two\n\nmore\n");
    let (head, _) = client.call(&format!("PUT {path}\n{version}\nstale"));
    assert!(head.starts_with("409|"), "{head}");
    let (head, _) = client.call("POST commit?path=ghi%20ch%C3%BA.md\n\nSửa");
    assert!(head.starts_with("200|"), "{head}");
    assert_eq!(dir.git(&["log", "-1", "--format=%s"]).trim(), "Sửa");
    let (head, image) = client.call("GET raw/pic.svg\n\n");
    assert_eq!(
        (head.as_str(), image.as_slice()),
        ("200|image/svg+xml|", &b"<svg/>"[..])
    );
    assert!(
        client
            .call("GET file?path=../a.md\n\n")
            .0
            .starts_with("400|")
    );
    assert!(client.call("nonsense").0.starts_with("400|"));
}

#[test]
fn encrypt_refuses_plain_forged_and_repeated_messages() {
    let dir = Dir::repo();
    dir.write("a.md", "a\n");
    dir.write("pic.svg", "<svg/>");
    let folio = Folio::run(&dir.0, &["start", "--no-open", "--encrypt"], None);
    let client = Client::new(&folio);

    assert_eq!(folio.get("/api/files").status, 403);
    let fetch = [
        ("Sec-Fetch-Site", "same-origin"),
        ("Sec-Fetch-Dest", "image"),
    ];
    assert_eq!(folio.send("GET", "/raw/pic.svg", &fetch, b"").status, 403);

    let (_, stranger) = DhP256HkdfSha256::gen_keypair();
    let point = stranger.to_bytes();
    assert_eq!(Client::register(&folio, "guess", &point).status, 403);
    assert_eq!(Client::register(&folio, &folio.token, b"short").status, 400);
    assert_eq!(folio.send("POST", "/api/key", &[], b"").status, 403);

    let message = client.seal(b"GET files\n\n");
    let unknown = [("X-Id", "0000")];
    assert_eq!(
        folio.send("POST", "/api/sealed", &unknown, &message).status,
        403
    );
    let mut forged = message.clone();
    *forged.last_mut().unwrap() ^= 1;
    assert_eq!(client.post(&forged).status, 403);
    assert_eq!(client.post(b"short").status, 403);
    assert_eq!(client.post(&message).status, 200);
    assert_eq!(client.post(&message).status, 403);

    let tunnel = [("Host", "folio.example.com")];
    let page = folio.send("GET", "/", &tunnel, b"");
    assert_eq!(page.status, 200);
    let policy = page.header("Content-Security-Policy").unwrap();
    assert!(policy.contains("img-src data: blob:;"), "{policy}");
}
