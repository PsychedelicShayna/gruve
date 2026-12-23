#![cfg(target_os = "linux")]

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rustix::fs::{FlockOperation, flock};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, Permissions},
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::Command,
    thread,
};
use voiceportald::{
    Token,
    phones::{self, IssueError, Registry, Scope},
};

fn grant(registry: &Registry, scope: Scope, token: &str) -> phones::Permit {
    registry
        .authorize(
            scope,
            token.as_bytes().try_into().unwrap(),
            &Token::new(b"synthetic-shared").unwrap(),
        )
        .expect("issued credential must work")
}

#[test]
fn credentials_are_scoped_and_not_persisted() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("private/phones.json");
    phones::init(&path).unwrap();
    let reg = Registry::open(&path).unwrap();
    let a = phones::issue(&path, "", "shared", Some("shared-input")).unwrap();
    let b = phones::issue(&path, "Téléphone 🎤", "shared", None).unwrap();
    assert!(b.input.is_none());
    assert!(a.audio.starts_with("vp1_") && a.audio.len() == 32);
    assert_eq!(URL_SAFE_NO_PAD.decode(&a.audio[4..]).unwrap().len(), 21);
    let id = Sha256::new()
        .chain_update(b"voiceportal-phone-id-v1:")
        .chain_update(&a.audio)
        .finalize();
    assert_eq!(a.id, &format!("{id:x}")[..16]);
    let key = a.input.as_ref().unwrap();
    assert!(
        key.len() == 32
            && key
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    assert_eq!(phones::init(&path), Err(IssueError::Exists));
    let file = fs::read_to_string(&path).unwrap();
    let info = phones::list(&path).unwrap();
    assert!(info.shared_enabled && info.phones[0].input && !info.phones[1].input);
    assert_eq!(info.phones[0].name, format!("Phone {}", &a.id[..6]));
    let roster = serde_json::to_string(&info).unwrap();
    assert!(!roster.contains("verifier"));
    let input = a.input.as_ref().unwrap();
    for token in [&a.audio, &b.audio, input] {
        assert!(!file.contains(token) && !roster.contains(token));
    }
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let original = grant(&reg, Scope::Audio, &a.audio);
    assert!(original.same_generation(&grant(&reg, Scope::Input, input)));
    let shared = Token::new(b"shared").unwrap();
    assert!(
        reg.authorize(Scope::Audio, input.as_bytes().try_into().unwrap(), &shared)
            .is_none()
    );
    assert!(
        reg.authorize(
            Scope::Input,
            a.audio.as_bytes().try_into().unwrap(),
            &shared
        )
        .is_none()
    );
    let keep = grant(&reg, Scope::Audio, &b.audio);
    phones::rename(&path, &a.id, "Desk").unwrap();
    assert!(original.same_generation(&grant(&reg, Scope::Audio, &a.audio)));
    phones::remove(&path, &a.id).unwrap();
    reg.reload().unwrap();
    assert!(!original.is_valid() && keep.is_valid());
    assert_eq!(phones::remove(&path, &a.id), Err(IssueError::NotFound));
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
}

#[test]
fn errors_never_replace_existing_records() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("phones");
    assert!(phones::init(&tmp.path().join("create/../other")).is_err());
    assert!(!tmp.path().join("create").exists());
    phones::init(&file).unwrap();
    let issue = |p: &Path, name: &str| phones::issue(p, name, "shared", None);
    let a = issue(&file, "First").unwrap();
    let saved = fs::read(&file).unwrap();
    for bad in [" leading", "\u{202e}", "\n", &"x".repeat(65)] {
        assert!(matches!(issue(&file, bad), Err(IssueError::InvalidName)));
        assert_eq!(
            phones::rename(&file, &a.id, bad),
            Err(IssueError::InvalidName)
        );
    }
    let link = tmp.path().join("link");
    symlink(&file, &link).unwrap();
    assert!(issue(&link, "Refuse").is_err());
    fs::set_permissions(&file, Permissions::from_mode(0o644)).unwrap();
    assert!(issue(&file, "Refuse").is_err());
    assert!(fs::read(&file).unwrap() == saved);
    fs::set_permissions(&file, Permissions::from_mode(0o600)).unwrap();
    fs::write(&file, b"invalid").unwrap();
    assert!(issue(&file, "Refuse").is_err());
    assert!(fs::read(&file).unwrap() == b"invalid");
}

#[test]
fn shared_policy_survives_edits_and_writers_serialize() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("registry");
    phones::init(&path).unwrap();
    fs::write(
        &path,
        br#"{"version":1,"shared_enabled":false,"phones":[]}"#,
    )
    .unwrap();
    thread::scope(|scope| {
        for _ in 0..12 {
            scope.spawn(|| {
                for attempt in 0..3 {
                    match phones::issue(&path, "Desk", "shared", None) {
                        Ok(_) => break,
                        Err(IssueError::Busy) if attempt < 2 => continue,
                        Err(err) => panic!("concurrent issue failed: {err}"),
                    }
                }
            });
        }
    });
    let roster = phones::list(&path).unwrap();
    assert_eq!(roster.phones.len(), 12);
    assert!(!roster.shared_enabled);
    let lock = File::open(tmp.path()).unwrap();
    flock(&lock, FlockOperation::LockExclusive).unwrap();
    assert!(matches!(
        phones::issue(&path, "Busy", "shared", None),
        Err(IssueError::Busy)
    ));
    assert_eq!(phones::list(&path).unwrap().phones.len(), 12);
}

// Requires only Go's offline management commands. Never give the child a
// service configuration or make a connection to a running receiver.
#[test]
#[ignore = "set PORTAL_GO_REFERENCE as described in REGISTRY-WRITES.md"]
fn go_and_rust_edit_the_same_file() {
    let bin = std::env::var_os("PORTAL_GO_REFERENCE").expect("set PORTAL_GO_REFERENCE");
    assert!(Path::new(&bin).is_absolute());
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("phones.json");
    let config = tmp.path().join("config");
    fs::write(&config, format!("phones_file={}\n", path.display())).unwrap();
    let invoke = |args: &[&str]| {
        Command::new(&bin)
            .env_clear()
            .env("HOME", tmp.path())
            .current_dir(tmp.path())
            .arg("-config")
            .arg(&config)
            .args(args)
            .output()
            .unwrap()
    };
    let run = |args: &[&str]| {
        let output = invoke(args);
        assert!(output.status.success(), "Go administration failed");
        output.stdout
    };
    run(&["-init-phones", path.to_str().unwrap()]);
    let a = phones::issue(&path, "Téléphone", "shared", Some("shared-input")).unwrap();
    let b = phones::issue(&path, "Mic", "shared", None).unwrap();
    let compare = || {
        let from_go: serde_json::Value = serde_json::from_slice(&run(&["-list-phones"])).unwrap();
        let from_rust = serde_json::to_value(phones::list(&path).unwrap()).unwrap();
        assert!(from_go == from_rust);
    };
    compare();
    let reg = Registry::open(&path).unwrap();
    let old = grant(&reg, Scope::Audio, &a.audio);
    let lock = File::open(tmp.path()).unwrap();
    flock(&lock, FlockOperation::LockExclusive).unwrap();
    let unchanged = fs::read(&path).unwrap();
    assert!(!invoke(&["-name-phone", &a.id, "Locked"]).status.success());
    assert!(fs::read(&path).unwrap() == unchanged);
    drop(lock);
    run(&["-name-phone", &a.id, "Renamed"]);
    assert!(old.same_generation(&grant(&reg, Scope::Input, a.input.as_ref().unwrap())));
    compare();
    run(&["-remove-phone", &a.id]);
    reg.reload().unwrap();
    assert!(!old.is_valid());
    phones::remove(&path, &b.id).unwrap();
    compare();
    let next = tmp.path().join("second.json");
    phones::init(&next).unwrap();
    fs::write(&config, format!("phones_file={}\n", next.display())).unwrap();
    assert!(
        serde_json::from_slice::<serde_json::Value>(&run(&["-list-phones"])).unwrap()
            == serde_json::to_value(phones::list(&next).unwrap()).unwrap()
    );
    let c = phones::issue(&next, "New", "shared", None).unwrap();
    phones::rename(&next, &c.id, "After").unwrap();
    let listed: serde_json::Value = serde_json::from_slice(&run(&["-list-phones"])).unwrap();
    assert_eq!(listed["phones"][0]["name"], "After");
}

#[test]
fn failed_capacity_check_keeps_all_registrations() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("phones");
    phones::init(&path).unwrap();
    for _ in 0..128 {
        phones::issue(&path, "", "shared", None).unwrap();
    }
    let full = fs::read(&path).unwrap();
    assert!(matches!(
        phones::issue(&path, "Extra", "shared", None),
        Err(IssueError::Full)
    ));
    assert!(fs::read(&path).unwrap() == full);
    assert_eq!(phones::list(&path).unwrap().phones.len(), 128);
}
