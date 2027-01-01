//! Updates of a Mac's app, with real bundles and disk images.
#![cfg(target_os = "macos")]

use excalidraw_rs::bundle;
use excalidraw_rs::update::{Edition, State, Updates, sha256};
use serde_json::json;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

fn run(name: &str, args: &[&str]) -> String {
    let out = Command::new(name).args(args).output().unwrap();
    assert!(out.status.success(), "{name} {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

fn text(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("excalidraw-rs-{name}-{}", excalidraw_rs::model::new_id()));
    std::fs::create_dir(&dir).unwrap();
    dir
}

/// An app as `macos/build.sh` makes it, with a version that can be told from others.
fn app(dir: &Path, version: &str) -> PathBuf {
    let bundle = dir.join("My Excalidraw.app");
    let program = bundle.join("Contents/MacOS/excalidraw-rs");
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_excalidraw-rs"), &program).unwrap();
    let info = include_str!("../macos/Info.plist").replace("VERSION", version);
    std::fs::write(bundle.join("Contents/Info.plist"), info).unwrap();
    run("codesign", &["--force", "--sign", "-", text(&bundle)]);
    program
}

fn version(program: &Path) -> String {
    let info = std::fs::read_to_string(bundle::of(program).unwrap().join("Contents/Info.plist")).unwrap();
    let from = info.split("<key>CFBundleVersion</key>").nth(1).unwrap();
    from.split("<string>").nth(1).unwrap().split('<').next().unwrap().into()
}

fn image(of: &Path) -> Vec<u8> {
    let to = folder("made").join("new.dmg");
    run("hdiutil", &["create", "-quiet", "-volname", "Excalidraw RS", "-srcfolder", text(of), "-fs", "HFS+", "-format", "UDZO", text(&to)]);
    let data = std::fs::read(&to).unwrap();
    std::fs::remove_dir_all(to.parent().unwrap()).unwrap();
    data
}

/// Offers a release with this file for both kinds of Macs. Counts how often the file is fetched.
fn server(data: Vec<u8>) -> (String, Arc<AtomicUsize>) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    let digest = format!("sha256:{}", sha256(&data).unwrap());
    let assets = ["app-99.0.0-macos-arm64.dmg", "app-99.0.0-macos-x86_64.dmg"]
        .map(|n| json!({ "name": n, "size": data.len(), "digest": digest, "browser_download_url": format!("{at}/file") }));
    let release = json!({ "tag_name": "v99.0.0", "assets": assets }).to_string().into_bytes();
    let fetched = Arc::new(AtomicUsize::new(0));
    let count = fetched.clone();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let lines = BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok);
            let head: Vec<String> = lines.take_while(|l| !l.is_empty()).collect();
            let file = head[0].contains("/file");
            count.fetch_add(file as usize, Ordering::Relaxed);
            let body = if file { &data } else { &release };
            let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
            let _ = s.write_all(body);
        }
    });
    (at + "/latest", fetched)
}

/// Finds the release and gets it.
fn update(program: &Path, source: &str) -> State {
    let ctx = egui::Context::default();
    let mut u = Updates::of(program.into(), source);
    assert_eq!(u.edition, Edition::Bundle);
    let wait = |u: &mut Updates| {
        while matches!(u.state, State::Looking(_) | State::Downloading { .. }) {
            u.update(&ctx, false);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    u.look(&ctx, true);
    wait(&mut u);
    let State::Available(r) = &u.state else { panic!("not found") };
    u.download(&ctx, r.clone());
    wait(&mut u);
    u.state
}

fn names(dir: &Path) -> Vec<String> {
    let mut all: Vec<_> = dir.read_dir().unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
    all.sort();
    all
}

#[test]
fn an_app_is_replaced() {
    let (here, there) = (folder("here"), folder("there"));
    let program = app(&here, "1.0.0");
    app(&there, "99.0.0");
    // as in the real one
    std::os::unix::fs::symlink("/Applications", there.join("Applications")).unwrap();
    let state = update(&program, &server(image(&there)).0);
    if let State::Failed(why, _) = &state {
        panic!("{why}");
    }
    assert!(matches!(&state, State::Ready { start, .. } if *start == program));
    // it waits next to the old one, out of sight, for as long as that runs
    let mut running = Command::new("sleep").arg("60").spawn().unwrap();
    let mut finish = bundle::finish(&program, running.id(), "/usr/bin/true").unwrap();
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!((version(&program), names(&here)), ("1.0.0".into(), vec![".My Excalidraw.app.new".into(), "My Excalidraw.app".into()]));
    running.kill().unwrap();
    running.wait().unwrap();
    assert!(finish.wait().unwrap().success());
    assert_eq!(version(&program), "99.0.0");
    let whole = bundle::of(&program).unwrap();
    run("codesign", &["--verify", "--deep", "--strict", text(whole)]);
    // macOS would ask about it again otherwise
    assert!(!run("xattr", &["-r", text(whole)]).contains("quarantine"));
    // AI apps may still use the old one, until the next start
    assert_eq!(names(&here), [".My Excalidraw.app.old1", "My Excalidraw.app"]);
    std::fs::write(here.join(".My Excalidraw.app.old"), "someone else's").unwrap();
    std::fs::create_dir(here.join(".My Excalidraw.app.new")).unwrap();
    bundle::clean_up(whole);
    assert_eq!(names(&here), [".My Excalidraw.app.old", "My Excalidraw.app"]);
    assert!(!run("mount", &[]).contains("excalidraw-rs-image"));
    // without a new one it opens as it was
    std::fs::remove_file(here.join(".My Excalidraw.app.old")).unwrap();
    assert!(bundle::finish(&program, u32::MAX >> 2, "/usr/bin/true").unwrap().wait().unwrap().success());
    assert_eq!((version(&program), names(&here)), ("99.0.0".into(), vec!["My Excalidraw.app".into()]));
    std::fs::remove_dir_all(here).unwrap();
    std::fs::remove_dir_all(there).unwrap();
}

#[test]
fn what_cant_run_changes_nothing() {
    let (here, there) = (folder("stays"), folder("broken"));
    let program = app(&here, "1.0.0");
    let is_as_before = |data: Vec<u8>, what: &str| {
        let state = update(&program, &server(data).0);
        assert!(matches!(&state, State::Failed(_, Some(_))), "{what}");
        assert_eq!((version(&program), names(&here)), ("1.0.0".into(), vec!["My Excalidraw.app".into()]), "{what}");
    };
    is_as_before(b"not a disk image".to_vec(), "no image");
    std::fs::write(there.join("Read me.txt"), "nothing else").unwrap();
    is_as_before(image(&there), "no app");
    // something changed after it was signed
    let new = app(&there, "99.0.0");
    let info = bundle::of(&new).unwrap().join("Contents/Info.plist");
    std::fs::write(&info, std::fs::read_to_string(&info).unwrap().replace("99.0.0", "99.0.1")).unwrap();
    is_as_before(image(&there), "changed");
    // whole, but it can't start
    std::fs::copy("/usr/bin/false", &new).unwrap();
    run("codesign", &["--force", "--sign", "-", text(bundle::of(&new).unwrap())]);
    is_as_before(image(&there), "can't start");
    assert!(!run("mount", &[]).contains("excalidraw-rs-image"));
    std::fs::remove_dir_all(here).unwrap();
    std::fs::remove_dir_all(there).unwrap();
}

/// Opened in the disk image that it came in, for example.
#[test]
fn an_app_that_cant_change_says_so_before_downloading() {
    let there = folder("image");
    app(&there, "1.0.0");
    let (file, open) = (folder("file"), folder("open"));
    std::fs::write(file.join("a.dmg"), image(&there)).unwrap();
    run("hdiutil", &["attach", "-nobrowse", "-readonly", "-mountpoint", text(&open), text(&file.join("a.dmg"))]);
    let (source, fetched) = server(b"never fetched".to_vec());
    let state = update(&open.join("My Excalidraw.app/Contents/MacOS/excalidraw-rs"), &source);
    run("hdiutil", &["detach", "-force", text(&open)]);
    assert!(matches!(&state, State::Failed(why, Some(_)) if why.contains("Applications folder")));
    assert_eq!(fetched.load(Ordering::Relaxed), 0);
    for d in [there, file, open] {
        std::fs::remove_dir_all(d).unwrap();
    }
}

#[test]
fn only_a_bundle_is_one() {
    let of = |p: &str| bundle::of(Path::new(p)).map(|b| b.to_str().unwrap().to_string());
    assert_eq!(of("/Applications/A b.app/Contents/MacOS/x").as_deref(), Some("/Applications/A b.app"));
    for p in ["/a/target/release/excalidraw-rs", "/a.app/b/c/x", "/a/Contents/MacOS/x", "x", "/x"] {
        assert_eq!(of(p), None, "{p}");
    }
}
