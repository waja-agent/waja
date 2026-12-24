use waja_speech::{DEFAULT_PAUSE_MS, Event::*, Heard, Recording, Spare, Stop, Turn, WINDOW, Windows, decode_segment};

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
        (9_099, Speech(true)),
        (12_000, Speech(false)),
        (12_999, Speech(false)),
    ] {
        assert_eq!(r.update(time, event), None);
    }
    assert_eq!(r.update(13_000, Tick), Some(Stop::Finish));
    assert_eq!(r.update(13_001, Tick), None);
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

#[test]
fn a_microphone_with_any_sound_is_kept_and_no_other_is_opened() {
    let mut spare = Spare::default();
    spare.hear(0.0);
    spare.hear(0.002); // the noise of a quiet room
    for ms in [0, 300, 2_000, 9_000] {
        assert_eq!(spare.turn(ms), Turn::Stay);
    }
    assert!(spare.heard());
}

#[test]
fn a_dead_microphone_gives_way_to_the_other_one_and_no_word_is_lost() {
    let mut spare = Spare::default();
    // what a muted headset decodes to: nothing, or the last bit
    spare.hear(0.0);
    spare.hear(0.000_03);
    assert_eq!(spare.turn(299), Turn::Stay);
    assert_eq!(spare.turn(300), Turn::Open);
    assert_eq!(spare.turn(320), Turn::Stay, "it is opened once");
    spare.keep(&[0.1, 0.2]);
    spare.keep(&[0.3]);
    assert_eq!(spare.turn(1_999), Turn::Stay);
    assert_eq!(spare.turn(2_000), Turn::Switch(vec![0.1, 0.2, 0.3]));
    assert_eq!(spare.turn(2_020), Turn::Stay, "and takes over once");
}

#[test]
fn a_slow_headset_is_used_as_soon_as_it_is_heard() {
    let mut spare = Spare::default();
    assert_eq!(spare.turn(300), Turn::Open);
    spare.keep(&[0.1; 64]);
    spare.hear(0.01);
    assert_eq!(spare.turn(1_500), Turn::Drop);
    assert_eq!(spare.turn(2_000), Turn::Stay);
}

#[test]
fn the_other_microphone_is_judged_by_its_own_sound() {
    let mut spare = Spare::default();
    assert_eq!(spare.turn(300), Turn::Open);
    assert_eq!(spare.turn(2_000), Turn::Switch(vec![]));
    assert!(!spare.heard());
    spare.hear(0.02);
    assert!(spare.heard());
}

#[test]
fn a_short_word_is_not_lost_when_the_key_is_released_before_the_other_microphone_took_over() {
    let mut spare = Spare::default();
    assert_eq!(spare.turn(300), Turn::Open);
    spare.keep(&[0.4, 0.5]);
    assert_eq!(spare.stop(), Turn::Switch(vec![0.4, 0.5]));
    assert_eq!(spare.stop(), Turn::Stay);
    // a microphone that works keeps its recording
    let mut spare = Spare::default();
    assert_eq!(spare.turn(300), Turn::Open);
    spare.keep(&[0.4]);
    spare.hear(0.2);
    assert_eq!(spare.stop(), Turn::Drop);
    // nothing was opened beside it yet
    assert_eq!(Spare::default().stop(), Turn::Stay);
}

fn tapped() -> Recording {
    let mut r = Recording::new(DEFAULT_PAUSE_MS);
    assert_eq!(r.update(0, Release), None);
    r
}

#[test]
fn a_noise_without_words_does_not_end_the_recording() {
    let mut r = tapped();
    r.heard(Heard::Noise);
    // the click on Allow, or a chair
    for (time, event) in [(500, Speech(true)), (900, Speech(false)), (1_900, Tick)] {
        assert_eq!(r.update(time, event), None);
    }
    assert!(r.waiting(), "it goes on listening");
    // the time to begin counts from the noise
    assert_eq!(r.update(9_000, Tick), None);
    r.heard(Heard::Words);
    for (time, event) in [(9_500, Speech(true)), (11_000, Speech(false)), (11_999, Tick)] {
        assert_eq!(r.update(time, event), None);
    }
    assert_eq!(r.update(12_000, Tick), Some(Stop::Finish));
}

#[test]
fn a_pause_waits_for_the_words_that_are_still_being_read() {
    let mut r = tapped();
    r.heard(Heard::Reading);
    for (time, event) in [(500, Speech(true)), (900, Speech(false)), (2_500, Tick)] {
        assert_eq!(r.update(time, event), None);
    }
    r.heard(Heard::Words);
    assert_eq!(r.update(2_520, Tick), Some(Stop::Finish));
}

#[test]
fn noise_alone_ends_after_eight_quiet_seconds_or_half_a_minute() {
    let mut r = tapped();
    r.heard(Heard::Noise);
    for (time, event) in [(500, Speech(true)), (900, Speech(false)), (1_900, Tick), (9_899, Tick)] {
        assert_eq!(r.update(time, event), None);
    }
    assert_eq!(r.update(9_900, Tick), Some(Stop::NoSpeech));

    let mut r = tapped();
    r.heard(Heard::Noise);
    let end = (0..40_000).step_by(100).find_map(|ms| {
        let loud = ms % 3_000 < 1_000;
        r.update(ms, Speech(loud)).map(|stop| (ms, stop))
    });
    let (ms, stop) = end.expect("a noisy room cannot keep the microphone open");
    assert_eq!(stop, Stop::NoSpeech);
    assert!((30_000..33_000).contains(&ms), "{ms}");
}

#[test]
fn the_user_can_end_a_recording_whatever_was_heard() {
    for heard in [Heard::Noise, Heard::Reading, Heard::Words] {
        let mut r = Recording::new(DEFAULT_PAUSE_MS);
        r.heard(heard);
        assert_eq!(r.update(500, Speech(true)), None);
        assert_eq!(r.update(900, Release), Some(Stop::Finish));
    }
}
