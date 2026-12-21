//! Offline processing for the English and Thai speech helper. The caller owns the microphone,
//! the detector and the clock. Nothing here sends a message or approves a command.

pub const SAMPLE_RATE: usize = 16_000;
pub const WINDOW: usize = 512;
const LEAD: usize = SAMPLE_RATE * 3 / 10;

/// One recording, after resampling to 16 kHz mono. Keep at most one incomplete
/// detector window between callbacks, regardless of the size of the input.
pub struct Windows {
    samples: [f32; WINDOW],
    used: usize,
}

impl Default for Windows {
    fn default() -> Self {
        Self {
            samples: [0.0; WINDOW],
            used: 0,
        }
    }
}

impl Windows {
    pub fn push(&mut self, mut input: &[f32], mut detect: impl FnMut(&[f32; WINDOW])) {
        while !input.is_empty() {
            let count = input.len().min(WINDOW - self.used);
            self.samples[self.used..self.used + count].copy_from_slice(&input[..count]);
            self.used += count;
            input = &input[count..];
            if self.used == WINDOW {
                detect(&self.samples);
                self.used = 0;
            }
        }
    }

    /// On release, deliver the last partial window before flushing the detector.
    /// On cancellation, drop the recording instead.
    pub fn finish(mut self, detect: impl FnOnce(&[f32; WINDOW])) {
        if self.used != 0 {
            self.samples[self.used..].fill(0.0);
            detect(&self.samples);
        }
    }
}

/// Speech recognition can miss the first word after a VAD cut. Give only the decoder
/// 300 ms of silence, so neither the input level nor the stop timer sees it.
pub fn decode_segment(samples: &[f32], decode: impl FnOnce(&[f32]) -> String) -> String {
    if samples.is_empty() {
        return String::new();
    }
    let mut audio = Vec::with_capacity(LEAD + samples.len());
    audio.resize(LEAD, 0.0);
    audio.extend_from_slice(samples);
    let text = decode(&audio);
    text.trim().replace("\u{0e4d}\u{0e32}", "ำ")
}

const TAP_MS: u64 = 300;
const NO_SPEECH_MS: u64 = 8_000;
pub const DEFAULT_PAUSE_MS: u64 = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A detector transition. A long utterance stays active until Speech(false).
    Speech(bool),
    Release,
    Tick,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// Stop the microphone and flush both detector and decoder. A short final
    /// word can still be buffered, even if no speech was reported yet.
    Finish,
    NoSpeech,
    Cancelled,
}

#[derive(Clone, Copy)]
enum Activity {
    Waiting,
    Speaking,
    QuietSince(u64),
    Stopped,
}

/// One shortcut press. Times are elapsed milliseconds from the press, supplied
/// by the host. A new press needs a new recording.
pub struct Recording {
    pause_ms: u64,
    tapped: bool,
    activity: Activity,
}

impl Recording {
    pub fn new(pause_ms: u64) -> Self {
        Self {
            pause_ms: pause_ms.clamp(500, 5_000),
            tapped: false,
            activity: Activity::Waiting,
        }
    }

    /// Tell the host to stop exactly once. Ticks must also run when the input
    /// device delivers no samples.
    pub fn update(&mut self, elapsed_ms: u64, event: Event) -> Option<Stop> {
        let stop = match (self.activity, event) {
            (Activity::Stopped, _) => return None,
            (_, Event::Cancel) => Stop::Cancelled,
            (Activity::Waiting, _) if elapsed_ms >= NO_SPEECH_MS => Stop::NoSpeech,
            (Activity::QuietSince(since), _) if self.tapped && elapsed_ms.saturating_sub(since) >= self.pause_ms => {
                Stop::Finish
            }
            (_, Event::Release) if !self.tapped && elapsed_ms >= TAP_MS => Stop::Finish,
            (activity, event) => {
                match (activity, event) {
                    (_, Event::Release) => self.tapped = true,
                    (_, Event::Speech(true)) => self.activity = Activity::Speaking,
                    (Activity::Speaking, Event::Speech(false)) => self.activity = Activity::QuietSince(elapsed_ms),
                    _ => {}
                }
                return None;
            }
        };
        self.activity = Activity::Stopped;
        Some(stop)
    }
}
