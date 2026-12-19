use waja_app::port::{Call, Secret};

#[test]
fn a_secret_is_not_printed() {
    let call = Call::Key {
        provider: "custom".into(),
        key: Secret::new("sk-test-1234".into()),
    };
    assert_eq!(format!("{call:?}"), r#"Key { provider: "custom", key: Secret(..) }"#);
    assert!(!format!("{call:#?}").contains("1234"));
    let Call::Key { key, .. } = call else { unreachable!() };
    assert_eq!(key.reveal(), "sk-test-1234", "one method gives the text");
}
