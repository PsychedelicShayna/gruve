use super::*;
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};
use tempfile::{NamedTempFile, tempdir};

fn phone(n: u8) -> Value {
    fn digest(scope: &str, byte: u8) -> String {
        let mut hash = Sha256::new();
        hash.update(format!("voiceportal-phone-{scope}-v1:"));
        hash.update([byte; 32]);
        format!("{:x}", hash.finalize())
    }
    json!({"id":format!("{n:016x}"),"name":"Desk 🎤",
        "audio_verifier":digest("audio",n),"input_verifier":digest("input",n.wrapping_add(1))})
}

fn book(phones: Vec<Value>) -> Value {
    json!({"version":1,"shared_enabled":true,"phones":phones})
}

fn replace(path: &Path, doc: &Value) {
    let mut f = NamedTempFile::new_in(path.parent().unwrap()).unwrap();
    write!(f, "{doc}").unwrap();
    f.persist(path).unwrap();
}

fn login(registry: &Registry, scope: Scope, key: u8) -> Option<Permit> {
    registry.authorize(scope, &[key; 32], &Token::new(&[255; 32]).unwrap())
}

#[test]
fn rename_keeps_generation_while_rotation_and_outage_revoke() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("phones");
    let mut doc = book(vec![phone(1), phone(3)]);
    replace(&path, &doc);
    let r = Registry::open(&path).unwrap();
    let a = login(&r, Scope::Audio, 1).unwrap();
    let b = login(&r, Scope::Input, 4).unwrap();
    let shared = login(&r, Scope::Audio, 255).unwrap();
    assert!(a.same_generation(&login(&r, Scope::Input, 2).unwrap()));
    assert!(!a.same_generation(&b));
    assert!(login(&r, Scope::Audio, 2).is_none());
    assert!(login(&r, Scope::Input, 1).is_none());
    doc["phones"][0]["name"] = json!("A\u{301} 🎤");
    replace(&path, &doc);
    assert!(a.same_generation(&login(&r, Scope::Audio, 1).unwrap()));
    doc["phones"][0]
        .as_object_mut()
        .unwrap()
        .remove("input_verifier");
    doc["shared_enabled"] = json!(false);
    replace(&path, &doc);
    assert!(login(&r, Scope::Input, 2).is_none());
    assert!(login(&r, Scope::Audio, 255).is_none());
    assert!(!a.is_valid() && !shared.is_valid() && b.is_valid());
    let new = login(&r, Scope::Audio, 1).unwrap();
    assert!(!new.same_generation(&a));
    fs::remove_file(&path).unwrap();
    assert!(r.reload().is_err());
    assert!(!b.is_valid() && !new.is_valid());
    replace(&path, &doc);
    assert!(!b.same_generation(&login(&r, Scope::Input, 4).unwrap()));
    assert!(!b.is_valid());
}

#[test]
fn legacy_padding_and_last_owner_drop() {
    let registry = Registry::legacy();
    let other = registry.clone();
    let shared = Token::new(b"test").unwrap();
    let mut field = [0; 32];
    field[..4].copy_from_slice(b"test");
    let permit = registry.authorize(Scope::Audio, &field, &shared).unwrap();
    assert!(permit.phone_id().is_none());
    field[31] = 1;
    assert!(registry.authorize(Scope::Audio, &field, &shared).is_none());
    drop(registry);
    assert!(permit.is_valid());
    drop(other);
    assert!(permit.wait_revoked(Duration::ZERO));
}

#[test]
fn reject_duplicate_verifiers_ids_and_ambiguous_documents() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("phones");
    let mut first = phone(1);
    let mut second = phone(2);
    second["input_verifier"] = first["audio_verifier"].clone();
    replace(&path, &book(vec![first.clone(), second]));
    assert!(Registry::open(&path).is_err());
    first["id"] = phone(3)["id"].clone();
    replace(&path, &book(vec![first.clone(), phone(3)]));
    assert!(Registry::open(&path).is_err());
    replace(
        &path,
        &book(vec![json!([first["id"], "Desk", first["audio_verifier"]])]),
    );
    assert!(Registry::open(&path).is_err());
    for text in [
        r#"[1,true,[]]"#,
        r#"{"version":1,"shared_enabled":false,"shared_enabled":true,"phones":[]}"#,
        r#"{"Version":1,"shared_enabled":true,"phones":[]}"#,
    ] {
        fs::write(&path, text).unwrap();
        assert!(Registry::open(&path).is_err());
    }
    replace(&path, &book((0..128).map(phone).collect()));
    assert!(Registry::open(&path).is_ok());
    replace(&path, &book((0..129).map(phone).collect()));
    assert!(Registry::open(&path).is_err());
}

#[test]
fn go_printable_label_boundaries() {
    assert!(file::valid_name(&"語".repeat(64)));
    assert!(file::valid_name("A\u{301} 🎤"));
    for bad in [
        "",
        " leading",
        "trailing ",
        "X\u{a0}Y",
        "X\u{202e}",
        "a\u{200d}b",
        "a\n",
        &"🎤".repeat(65),
    ] {
        assert!(!file::valid_name(bad));
    }
}

#[test]
fn unsafe_files_revoke_previous_permits() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("phones");
    replace(&path, &book(vec![]));
    let r = Registry::open(&path).unwrap();
    let p = login(&r, Scope::Audio, 255).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    assert!(login(&r, Scope::Audio, 255).is_none());
    assert!(!p.is_valid());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(Registry::open(dir.path().join("./phones")).is_err());
    let link = dir.path().join("link");
    symlink(&path, &link).unwrap();
    assert!(Registry::open(link).is_err());
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o720)).unwrap();
    assert!(r.reload().is_err());
}

#[test]
fn idle_permits_wake_across_atomic_replacement_and_timer_fallback() {
    for fallback in [false, true] {
        let dir = tempdir().unwrap();
        let path = dir.path().join("phones");
        replace(&path, &book(vec![phone(1)]));
        let r = Registry::open(&path).unwrap();
        let p = login(&r, Scope::Audio, 1).unwrap();
        let guard = if fallback {
            r.watch_with(None)
        } else {
            r.watch()
        }
        .unwrap();
        let shared = login(&r, Scope::Input, 255).unwrap();
        let waiter = p.clone();
        let t = std::thread::spawn(move || waiter.wait_revoked(Duration::from_secs(2)));
        replace(&path, &book(vec![]));
        assert!(t.join().unwrap());
        assert!(!p.is_valid() && shared.is_valid());
        drop(guard);
        fs::remove_file(&path).unwrap();
        assert!(!shared.wait_revoked(Duration::from_millis(350)));
        assert!(r.reload().is_err());
        assert!(!shared.is_valid());
    }
}
