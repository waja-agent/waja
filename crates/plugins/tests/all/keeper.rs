//! The keeper: how both sides prove that they have the key.

use std::path::Path;
use waja_plugins::keeper::wire::*;

const KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const OTHER: &str = "ff0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

fn key(digits: &str) -> Key {
    Key::from_hex(digits).unwrap()
}

fn hello(version: &str) -> Hello {
    Hello::new(version)
}

/// The two sides of one connection, each with its key.
fn sides(app_key: &str, keeper_key: &str) -> (Session, Session) {
    let (app, keeper) = (hello("1.0.0"), hello("1.0.0"));
    (
        Session::new(&key(app_key), &app, &keeper, Side::App),
        Session::new(&key(keeper_key), &app, &keeper, Side::Keeper),
    )
}

fn pair(key: &str) -> (Session, Session) {
    sides(key, key)
}

#[test]
fn both_sides_prove_the_key_and_talk() {
    let (mut app, mut keeper) = pair(KEY);
    assert!(app.proves(&keeper.proof()) && keeper.proves(&app.proof()));
    assert!(!app.proves(&app.proof()), "its own proof is none of the other side");
    assert!(!keeper.proves(&keeper.proof()));
    for line in [r#"{"list":{}}"#, "", "ก ข", "a b  c"] {
        let sealed = app.seal(line);
        assert_eq!(keeper.open(&sealed).unwrap(), line);
        let sealed = keeper.seal(line);
        assert_eq!(app.open(&sealed).unwrap(), line);
    }
}

#[test]
fn the_bytes_on_the_wire_are_as_the_plan_has_them() {
    use waja_util::hash::{hex, hmac_sha256};
    let side = |version: &str, nonce: &str| Hello {
        version: version.into(),
        nonce: nonce.into(),
    };
    let (app, keeper) = (side("1.0.0", KEY), side("1.1.0", OTHER));
    let secret: Vec<u8> = (0..32).collect();
    // an app and a keeper of two versions have to agree on them
    for (side, name) in [(Side::App, "app"), (Side::Keeper, "keeper")] {
        let mut session = Session::new(&key(KEY), &app, &keeper, side);
        let text = format!("{name}\nwaja keeper 1\n1.0.0\n{KEY}\n1.1.0\n{OTHER}");
        let way = hmac_sha256(&secret, text.as_bytes());
        assert_eq!(session.proof(), hex(&hmac_sha256(&way, b"proof")));
        for n in 0..2u64 {
            let signed = [&n.to_be_bytes()[..], b"line"].concat();
            let wanted = format!("{} line", hex(&hmac_sha256(&way, &signed)));
            assert_eq!(session.seal("line"), wanted);
        }
    }
}

#[test]
fn a_line_is_taken_once_and_only_from_the_other_side() {
    let (mut app, mut keeper) = pair(KEY);
    let first = app.seal(r#"{"list":{}}"#);
    assert_eq!(keeper.open(&first).unwrap(), r#"{"list":{}}"#);
    assert!(keeper.open(&first).is_err(), "played again");

    let (mut app, mut keeper) = pair(KEY);
    let (one, two) = (app.seal("1"), app.seal("2"));
    assert!(
        keeper.open(&two).is_err() && keeper.open(&one).is_err(),
        "a connection whose lines came in another order is of no use any more"
    );

    let (mut app, _) = pair(KEY);
    let mine = app.seal("1");
    assert!(app.open(&mine).is_err(), "sent back");
}

#[test]
fn a_line_that_was_changed_or_is_not_signed_ends_it() {
    let line = r#"{"chat":{"number":1,"line":{"answer":{"id":4,"allow":"no"}}}}"#;
    let changes: [fn(&str) -> String; 7] = [
        |sealed| sealed.replace("\"no\"", "\"once\""),
        |sealed| sealed[65..].to_string(),
        |sealed| sealed[..64].to_string(),
        |sealed| format!("{}{}", "0".repeat(64), &sealed[64..]),
        |sealed| sealed.replacen(' ', "\t", 1),
        |sealed| format!("ก{sealed}"),
        |_| String::new(),
    ];
    for change in changes {
        let (mut app, mut keeper) = pair(KEY);
        let good = app.seal(line);
        let changed = change(&good);
        assert!(keeper.open(&changed).is_err(), "{changed}");
        assert!(keeper.open(&good).is_err(), "the right one comes too late: {changed}");
        assert!(keeper.open(&app.seal(line)).is_err(), "and it stays so");
    }
    // a change that is refused does not say which byte was wrong
    let (mut app, mut keeper) = pair(KEY);
    let error = keeper.open(&app.seal(line).replace("\"no\"", "\"once\"")).unwrap_err();
    assert!(!error.to_string().contains("once") && !error.to_string().contains(KEY));
}

#[test]
fn a_wrong_key_proves_nothing() {
    let (mut app, mut keeper) = sides(OTHER, KEY);
    assert!(!keeper.proves(&app.proof()) && !app.proves(&keeper.proof()));
    assert!(keeper.open(&app.seal("1")).is_err());
    for bad in ["", "0", &"0".repeat(64), &"0".repeat(65), &"ก".repeat(64)] {
        assert!(!keeper.proves(bad), "{bad}");
    }
}

#[test]
fn an_old_proof_does_not_fit_a_new_nonce() {
    let (app, _) = pair(KEY);
    let (_, later) = pair(KEY);
    assert!(!later.proves(&app.proof()));
    let nonces: std::collections::HashSet<_> = (0..100).map(|_| hello("1").nonce).collect();
    assert_eq!(nonces.len(), 100);
}

#[test]
fn a_proof_binds_both_versions() {
    let (app, keeper) = (hello("1.0.0"), hello("1.0.0"));
    let told = |hello: &Hello, version: &str| Hello {
        version: version.into(),
        nonce: hello.nonce.clone(),
    };
    let keeps = Session::new(&key(KEY), &app, &keeper, Side::Keeper);
    for (app, keeper) in [
        (told(&app, "0.9.0"), keeper.clone()),
        (app.clone(), told(&keeper, "0.9.0")),
    ] {
        let session = Session::new(&key(KEY), &app, &keeper, Side::App);
        assert!(!keeps.proves(&session.proof()) && !session.proves(&keeps.proof()));
    }
}

#[test]
fn a_hello_that_could_be_read_in_two_ways_is_not_sound() {
    let good = hello("1.0.0");
    assert!(good.sound());
    let with = |version: &str, nonce: &str| Hello {
        version: version.into(),
        nonce: nonce.into(),
    };
    for bad in [
        with("1.0\n0", &good.nonce),
        with("", &good.nonce),
        with(&"1".repeat(65), &good.nonce),
        with("1.0.0", ""),
        with("1.0.0", &good.nonce[1..]),
        with("1.0.0", &format!("{}\n", &good.nonce[1..])),
    ] {
        assert!(!bad.sound(), "{bad:?}");
    }
}

#[test]
fn a_key_is_never_printed() {
    let secret = key(KEY);
    let (app, keeper) = (hello("1.0.0"), hello("1.0.0"));
    let session = Session::new(&secret, &app, &keeper, Side::App);
    assert_eq!(format!("{secret:?}"), "Key(..)");
    assert_eq!(format!("{session:?}"), "Session(..)");
    for bad in ["", "00", &KEY[1..], &format!("{KEY}0"), &KEY.replace('0', "x")] {
        assert!(Key::from_hex(bad).is_none(), "{bad}");
    }
}

#[test]
fn the_folder_is_short_enough_for_a_socket() {
    let root = waja_util::TempDir::new("keeper-test").unwrap();
    let mut home = root.path().to_path_buf();
    while home.as_os_str().len() < 500 {
        home.push("ก".repeat(20));
    }
    std::fs::create_dir_all(&home).unwrap();
    let folder = folder(&home).unwrap();
    assert!(folder.join("socket").as_os_str().len() <= 103, "{}", folder.display());
    assert!(folder.starts_with("/tmp"));
}

#[test]
fn two_homes_have_two_folders() {
    let root = waja_util::TempDir::new("keeper-test").unwrap();
    let home = |name: &str| {
        let home = root.path().join(name);
        std::fs::create_dir_all(&home).unwrap();
        home
    };
    let (a, b) = (home("a"), home("b"));
    assert_ne!(folder(&a).unwrap(), folder(&b).unwrap());
    // and a later version looks for a keeper at the same place
    let name = waja_util::hash::sha256_hex(a.canonicalize().unwrap().to_str().unwrap().as_bytes());
    let wanted = format!("/tmp/waja-keeper-{}", &name[..32]);
    assert_eq!(folder(&a).unwrap(), Path::new(&wanted));
    let link = root.path().join("link");
    std::os::unix::fs::symlink(&a, &link).unwrap();
    assert_eq!(folder(&a).unwrap(), folder(&link).unwrap(), "one home by two names");
    assert_eq!(folder(&a).unwrap(), folder(&root.path().join("b/../a")).unwrap());
    assert!(folder(Path::new("/there/is/no/such/home")).is_err());
}
