use waja_util::Utf8Stream;
use waja_util::text::{shorten, whole};

#[test]
fn shorten_keeps_both_ends() {
    let same = "a".repeat(20_000);
    assert_eq!(shorten(&same, 20_000), same);
    let long = format!("{}{}{}", "a".repeat(10_000), "ก".repeat(5), "b".repeat(10_000));
    let want = format!(
        "{}\n[... output shortened ...]\n{}",
        "a".repeat(10_000),
        "b".repeat(10_000)
    );
    assert_eq!(shorten(&long, 20_000), want);
}

#[test]
fn utf8_split_anywhere_decodes_whole() {
    let s = "สวัสดี 🙂 ok";
    let bytes = s.as_bytes();
    for i in 0..=bytes.len() {
        let mut d = Utf8Stream::new();
        let mut out = d.push(&bytes[..i]);
        out.push_str(&d.push(&bytes[i..]));
        out.push_str(&d.finish());
        assert_eq!(out, s, "split at {i}");
        assert!(!out.contains('\u{fffd}'));
    }
}

#[test]
fn invalid_bytes_become_replacement_chars() {
    let mut d = Utf8Stream::new();
    assert_eq!(d.push(b"a\xffb"), "a\u{fffd}b");
    assert_eq!(d.push(&[0xe0, 0xb8]), "");
    assert_eq!(d.finish(), "\u{fffd}");
    assert_eq!(d.finish(), "");
}

#[test]
fn a_json_text_gets_a_sign_for_half_a_character() {
    for (text, want) in [
        (r#""plain ก""#, r#""plain ก""#),
        (r#""\ud83d\ude42 \u0e01 \n""#, r#""\ud83d\ude42 \u0e01 \n""#),
        (r#""a\ud83d""#, r#""a\ufffd""#),
        (r#""\ude42\ud83d\ud83d\ude42""#, r#""\ufffd\ufffd\ud83d\ude42""#),
        // no such character: a backslash ahead of an `u`
        (r#""\\ud83d""#, r#""\\ud83d""#),
        (r#""\ud8"#, r#""\ud8"#),
        ("\\", "\\"),
        ("\\ก", "\\ก"),
    ] {
        assert_eq!(whole(text), want);
    }
}
