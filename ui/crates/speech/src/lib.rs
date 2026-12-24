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

/// The loudest sample of a microphone that gives nothing. A live one has more noise than this in a quiet
/// room; a headset that is muted, or whose link carries no sound, gives zeros or the last bit of 16.
const DEAD: f32 = 0.000_3;
/// When the microphone of the computer is opened beside one that has given no sound yet.
const ASIDE_MS: u64 = 300;
/// When it takes over. A wireless headset may need more than a second before its first sound.
const DEAD_MS: u64 = 2_000;

/// What to do about the microphone of the computer.
#[derive(Clone, Debug, PartialEq)]
pub enum Turn {
    Stay,
    /// Open it, and keep what it hears.
    Open,
    /// Close it: the chosen microphone works.
    Drop,
    /// Go on with it, beginning with what it has heard so far.
    Switch(Vec<f32>),
}

/// Watches whether the chosen microphone gives any sound. The system says that a headset is there and
/// recording while it sends nothing at all, so only the samples can tell.
#[derive(Default)]
pub struct Spare {
    heard: bool,
    open: bool,
    done: bool,
    kept: Vec<f32>,
}

impl Spare {
    /// The loudest sample of a piece from the microphone in use.
    pub fn hear(&mut self, level: f32) {
        self.heard |= level > DEAD;
    }

    /// What the other microphone heard meanwhile. It is thrown away unless that one takes over.
    pub fn keep(&mut self, samples: &[f32]) {
        self.kept.extend_from_slice(samples);
    }

    /// Whether the microphone in use has given any sound.
    pub fn heard(&self) -> bool {
        self.heard
    }

    pub fn turn(&mut self, elapsed_ms: u64) -> Turn {
        if self.done {
            return Turn::Stay;
        }
        if self.heard {
            self.done = true;
            self.kept = Vec::new();
            return if self.open { Turn::Drop } else { Turn::Stay };
        }
        if self.open && elapsed_ms >= DEAD_MS {
            self.done = true;
            return Turn::Switch(std::mem::take(&mut self.kept));
        }
        if !self.open && elapsed_ms >= ASIDE_MS {
            self.open = true;
            return Turn::Open;
        }
        Turn::Stay
    }

    /// The recording ends here. What was said by now counts, however short it was.
    pub fn stop(&mut self) -> Turn {
        if self.open { self.turn(DEAD_MS) } else { Turn::Stay }
    }
}

const TAP_MS: u64 = 300;
const NO_SPEECH_MS: u64 = 8_000;
/// How long a room may be noisy without a word before the microphone is closed.
const NO_WORDS_MS: u64 = 30_000;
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

/// What became of the sounds that the detector took for speech.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    /// There are words to send.
    Words,
    /// They are still being read.
    Reading,
    /// They had no word in them: a click, a chair, a breath.
    Noise,
}

#[derive(Clone, Copy)]
enum Activity {
    /// Nobody has spoken since then.
    Waiting(u64),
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
    heard: Heard,
}

impl Recording {
    pub fn new(pause_ms: u64) -> Self {
        Self {
            pause_ms: pause_ms.clamp(500, 5_000),
            tapped: false,
            activity: Activity::Waiting(0),
            heard: Heard::Words,
        }
    }

    /// Tell before each update what has been read so far. A pause ends the recording only after words.
    pub fn heard(&mut self, heard: Heard) {
        self.heard = heard;
    }

    /// Whether nobody has spoken yet, or what sounded like it was a noise.
    pub fn waiting(&self) -> bool {
        matches!(self.activity, Activity::Waiting(_))
    }

    /// Tell the host to stop exactly once. Ticks must also run when the input
    /// device delivers no samples.
    pub fn update(&mut self, elapsed_ms: u64, event: Event) -> Option<Stop> {
        let stop = match (self.activity, event) {
            (Activity::Stopped, _) => return None,
            (_, Event::Cancel) => Stop::Cancelled,
            (Activity::Waiting(since), _)
                if elapsed_ms.saturating_sub(since) >= NO_SPEECH_MS || elapsed_ms >= NO_WORDS_MS =>
            {
                Stop::NoSpeech
            }
            (Activity::QuietSince(since), Event::Speech(false) | Event::Tick)
                if self.tapped && elapsed_ms.saturating_sub(since) >= self.pause_ms && self.heard != Heard::Words =>
            {
                if self.heard == Heard::Noise {
                    self.activity = Activity::Waiting(elapsed_ms);
                }
                return None;
            }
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
