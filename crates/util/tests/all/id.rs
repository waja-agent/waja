use waja_util::id::{random_fraction, random_hex, random_id};

#[test]
fn random_id_has_the_asked_length_and_alphabet() {
    let a = random_id(10);
    assert_eq!(a.len(), 10);
    assert!(a.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
    assert_ne!(a, random_id(10));
}

#[test]
fn random_hex_is_two_chars_per_byte() {
    let h = random_hex(8);
    assert_eq!(h.len(), 16);
    assert!(h.chars().all(|c| c.is_ascii_hexdigit()));
}

#[test]
fn random_fraction_is_in_the_unit_interval() {
    let drawn: Vec<f64> = (0..1000).map(|_| random_fraction()).collect();
    assert!(drawn.iter().all(|x| (0.0..1.0).contains(x)));
    assert!(drawn.iter().any(|x| *x < 0.5) && drawn.iter().any(|x| *x >= 0.5));
}
