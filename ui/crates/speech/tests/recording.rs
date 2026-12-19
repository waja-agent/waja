use waja_speech::{DEFAULT_PAUSE_MS, Event::*, Recording, Stop, WINDOW, Windows, decode_segment};

#[test]
fn detector_windows_keep_every_sample_in_order() {
    let input: Vec<f32> = (1..=WINDOW * 3 + 7).map(|i| i as f32 / 2048.0).collect();
    for size in [1, 127, 511, 512, 513, 1024, 4096] {
        let mut windows = Windows::default();
        let mut seen = Vec::new();
        for chunk in input.chunks(size) {
            windows.push(chunk, |frame| seen.extend_from_slice(frame));
        }
        assert_eq!(seen.len(), WINDOW * 3);
        windows.finish(|frame| seen.extend_from_slice(frame));
        assert_eq!(&seen[..input.len()], input);
        assert_eq!(&seen[input.len()..], &[0.0; WINDOW - 7]);
    }
}

#[test]
fn finishing_an_empty_or_full_window_adds_nothing() {
    for size in [0, WINDOW, 2 * WINDOW] {
        let mut windows = Windows::default();
        let mut count = 0;
        windows.push(&vec![0.25; size], |_| count += 1);
        windows.finish(|_| panic!("unexpected trailing silence"));
        assert_eq!(count * WINDOW, size);
    }
}

#[test]
fn each_piece_gets_silence_before_its_first_word_and_sara_am_is_composed() {
    for samples in [&[0.2, -0.4][..], &[0.9]] {
        let text = decode_segment(samples, |audio| {
            assert_eq!(&audio[..4800], &[0.0; 4800]);
            assert_eq!(&audio[4800..], samples);
            "  น้\u{0e4d}า ค\u{0e4d}าสั่ง ๑๒๓ CSV\n".into()
        });
        assert_eq!(text, "น้ำ คำสั่ง ๑๒๓ CSV");
    }
    assert!(decode_segment(&[], |_| panic!("empty segment")).is_empty());
    assert!(decode_segment(&[0.1], |_| "  ".into()).is_empty());
}

#[test]
fn a_tap_waits_for_speech_and_one_unbroken_pause() {
    let mut r = Recording::new(DEFAULT_PAUSE_MS);
    for (time, event) in [
        (299, Release),
        (300, Release),
        (600, Speech(false)),
        (7_999, Speech(true)),
        (8_000, Tick),
        (8_100, Speech(false)),
        (9_599, Speech(true)),
        (12_000, Speech(false)),
        (13_499, Speech(false)),
    ] {
        assert_eq!(r.update(time, event), None);
    }
    assert_eq!(r.update(13_500, Tick), Some(Stop::Finish));
    assert_eq!(r.update(13_501, Tick), None);
}

#[test]
fn holding_ignores_pauses_and_releasing_flushes_even_a_short_piece() {
    let mut r = Recording::new(500);
    assert_eq!(r.update(10, Speech(true)), None);
    assert_eq!(r.update(500, Speech(false)), None);
    assert_eq!(r.update(9_500, Tick), None);
    assert_eq!(r.update(9_501, Release), Some(Stop::Finish));
    assert_eq!(Recording::new(500).update(300, Release), Some(Stop::Finish));
}

#[test]
fn silence_without_speech_expires_even_if_the_microphone_stalls() {
    for tap in [true, false] {
        let mut r = Recording::new(DEFAULT_PAUSE_MS);
        if tap {
            assert_eq!(r.update(12, Release), None);
        }
        assert_eq!(r.update(7_999, Tick), None);
        assert_eq!(r.update(8_000, Tick), Some(Stop::NoSpeech));
        assert_eq!(r.update(8_001, Release), None);
    }
}

#[test]
fn pause_limits_are_half_a_second_and_five_seconds() {
    for (setting, pause) in [(0, 500), (1_700, 1_700), (u64::MAX, 5_000)] {
        let mut r = Recording::new(setting);
        r.update(10, Release);
        r.update(20, Speech(true));
        r.update(50, Speech(false));
        assert_eq!(r.update(49 + pause, Tick), None);
        assert_eq!(r.update(50 + pause, Tick), Some(Stop::Finish));
    }
}

#[test]
fn cancelling_does_not_flush_or_finish_later() {
    let mut r = Recording::new(DEFAULT_PAUSE_MS);
    r.update(100, Speech(true));
    assert_eq!(r.update(600, Cancel), Some(Stop::Cancelled));
    for event in [Release, Speech(false), Tick, Cancel] {
        assert_eq!(r.update(10_000, event), None);
    }
}
