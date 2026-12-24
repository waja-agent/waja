//! A single recording per process. The only way to open a device is a listen
//! request on stdin. Closing the pipe cancels even during model initialization.
use std::collections::VecDeque;
use std::io::{self, BufRead, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde_json::{Value, json};
use sherpa_onnx::{
    LinearResampler, OfflineRecognizer, OfflineRecognizerConfig, VadModelConfig, VoiceActivityDetector, Wave,
};
use waja_speech::{
    DEFAULT_PAUSE_MS, Event, Heard, Recording, SAMPLE_RATE, Spare, Stop, Turn, WINDOW, Windows, decode_segment,
};

const RATE: i32 = SAMPLE_RATE as i32;
type Failure = &'static str;

fn report(event: Value) {
    let _ = writeln!(io::stdout().lock(), "{event}");
}

fn recognizer(dir: &str) -> Result<OfflineRecognizer, Failure> {
    let path = |name: &str| Some(format!("{dir}/{name}"));
    let mut cfg = OfflineRecognizerConfig::default();
    let model = &mut cfg.model_config;
    model.tokens = path("tokens.txt");
    model.num_threads = 2;
    model.whisper.encoder = path("encoder.int8.onnx");
    model.whisper.decoder = path("decoder.int8.onnx");
    model.whisper.language = Some(String::new());
    model.whisper.task = Some("transcribe".into());
    cfg.decoding_method = Some("greedy_search".into());
    OfflineRecognizer::create(&cfg).ok_or("model")
}

// Only complete VAD segments contribute to the sent text. Interim snapshots
// overlap, so each replaces the unfinished suffix without consuming audio.
enum Piece {
    Preview(Vec<f32>, Instant),
    Segment(Vec<f32>),
}

const PREVIEW_INTERVAL: Duration = Duration::from_millis(700);
/// How long a microphone may take to open before the user is told what it may wait for.
const ASKING: Duration = Duration::from_millis(600);

fn transcript(text: &mut String, piece: &str, preview: bool) -> String {
    let separator = if text.is_empty() || piece.is_empty() { "" } else { " " };
    if preview {
        format!("{text}{separator}{piece}")
    } else {
        text.push_str(separator);
        text.push_str(piece);
        text.clone()
    }
}

/// What the decoder has made of the segments so far, for the thread that listens.
#[derive(Clone, Default)]
struct Read {
    left: Arc<AtomicUsize>,
    words: Arc<AtomicBool>,
}

impl Read {
    fn heard(&self) -> Heard {
        // The decoder tells its words before it counts the segment as read, so this looks the other way round.
        let left = self.left.load(SeqCst) > 0;
        if self.words.load(SeqCst) {
            Heard::Words
        } else if left {
            Heard::Reading
        } else {
            Heard::Noise
        }
    }
}

fn decode(dir: &str, pieces: Receiver<Piece>, read: &Read) -> Result<String, Failure> {
    let model = recognizer(dir)?;
    let mut text = String::new();
    for input in pieces {
        let (samples, preview) = match input {
            Piece::Preview(_, at) if at.elapsed() >= PREVIEW_INTERVAL => continue,
            Piece::Preview(samples, _) => (samples, true),
            Piece::Segment(samples) => (samples, false),
        };
        let start = Instant::now();
        let piece = decode_segment(&samples, |audio| {
            let stream = model.create_stream();
            stream.set_option("language_candidates", "th,en");
            stream.accept_waveform(RATE, audio);
            model.decode(&stream);
            stream.get_result().map(|r| r.text).unwrap_or_default()
        });
        if !preview || !piece.is_empty() {
            let partial = transcript(&mut text, &piece, preview);
            report(json!({"partial": partial, "decode_ms": start.elapsed().as_millis()}));
        }
        if !preview {
            read.words.fetch_or(!text.is_empty(), SeqCst);
            read.left.fetch_sub(1, SeqCst);
        }
    }
    Ok(text)
}

struct Detector {
    vad: VoiceActivityDetector,
    windows: Windows,
    convert: Option<LinearResampler>,
    pieces: SyncSender<Piece>,
    read: Read,
    history: History,
    speech_start: Option<usize>,
    last_preview: Instant,
}

// Silero sometimes declares speech after a quiet initial syllable. Keep a
// bounded look-back, never repeating samples from an earlier utterance.
#[derive(Default)]
struct History {
    recent: VecDeque<f32>,
    count: usize,
    used: usize,
}

impl History {
    fn append(&mut self, samples: &[f32]) {
        self.count += samples.len();
        self.recent.extend(samples);
        self.recent.drain(..self.recent.len().saturating_sub(10 * SAMPLE_RATE));
    }

    fn snapshot(&self, start: usize) -> Vec<f32> {
        let oldest = self.count - self.recent.len();
        self.recent
            .iter()
            .skip(start.max(self.used).saturating_sub(oldest))
            .copied()
            .collect()
    }

    fn piece(&mut self, start: usize, audio: &[f32]) -> Vec<f32> {
        let oldest = self.count - self.recent.len();
        let from = start.saturating_sub(SAMPLE_RATE / 2).max(self.used).max(oldest);
        self.used = start + audio.len();
        self.recent
            .iter()
            .skip(from - oldest)
            .take(start.saturating_sub(from))
            .chain(audio)
            .copied()
            .collect()
    }
}

impl Detector {
    fn new(dir: &str, rate: i32, pieces: SyncSender<Piece>, read: Read) -> Result<Self, Failure> {
        let mut cfg = VadModelConfig::default();
        cfg.silero_vad.model = Some(format!("{dir}/silero_vad.int8.onnx"));
        cfg.silero_vad.threshold = 0.5;
        cfg.silero_vad.min_speech_duration = 0.25;
        cfg.silero_vad.min_silence_duration = 0.3;
        cfg.silero_vad.max_speech_duration = 8.0;
        cfg.silero_vad.window_size = WINDOW as i32;
        cfg.sample_rate = RATE;
        let vad = VoiceActivityDetector::create(&cfg, 20.0).ok_or("model")?;
        let convert = if rate == RATE {
            None
        } else {
            Some(LinearResampler::create(rate, RATE).ok_or("rate")?)
        };
        Ok(Self {
            vad,
            windows: Windows::default(),
            convert,
            pieces,
            read,
            history: History::default(),
            speech_start: None,
            last_preview: Instant::now(),
        })
    }

    fn push(&mut self, input: &[f32], last: bool) -> Result<bool, Failure> {
        let converted;
        let samples = if let Some(c) = &self.convert {
            converted = c.resample(input, last);
            &converted[..]
        } else {
            input
        };
        self.history.append(samples);
        self.windows.push(samples, |w| self.vad.accept_waveform(w));
        if last {
            std::mem::take(&mut self.windows).finish(|w| self.vad.accept_waveform(w));
            self.vad.flush();
        }
        let active = self.vad.detected() || !self.vad.is_empty();
        while let Some(segment) = self.vad.front() {
            let piece = self.history.piece(segment.start().max(0) as usize, segment.samples());
            self.speech_start = None;
            self.last_preview = Instant::now();
            self.read.left.fetch_add(1, SeqCst);
            self.pieces.try_send(Piece::Segment(piece)).map_err(|_| "decode")?;
            self.vad.pop();
        }
        if !last && self.vad.detected() {
            // Include the detector's look-back. The final segment uses the
            // exact VAD boundaries regardless of how many previews ran.
            let start = *self
                .speech_start
                .get_or_insert_with(|| self.history.count.saturating_sub(SAMPLE_RATE));
            if self.last_preview.elapsed() >= PREVIEW_INTERVAL {
                self.last_preview = Instant::now();
                // Snapshots are disposable. Never block microphone capture on inference.
                let _ = self
                    .pieces
                    .try_send(Piece::Preview(self.history.snapshot(start), self.last_preview));
            }
        }
        Ok(active)
    }
}

// CoreAudio can skip a cycle while the device starts. CPAL reports this
// through its error callback even though the stream keeps delivering samples.
// Repeated losses or a full queue invalidate the recording, never send it.
#[derive(Default)]
struct StreamHealth {
    losses: VecDeque<Instant>,
}

impl StreamHealth {
    fn check(&mut self, now: Instant, kind: cpal::ErrorKind) -> Result<(), Failure> {
        match kind {
            cpal::ErrorKind::Xrun => {
                while self
                    .losses
                    .front()
                    .is_some_and(|at| now.duration_since(*at) >= Duration::from_secs(1))
                {
                    self.losses.pop_front();
                }
                self.losses.push_back(now);
                if self.losses.len() < 3 { Ok(()) } else { Err("audio") }
            }
            cpal::ErrorKind::PermissionDenied | cpal::ErrorKind::DeviceNotAvailable => Err("mic"),
            _ => Err("audio"),
        }
    }
}

/// The microphone of the Mac itself, as CoreAudio calls it. Other systems have none by this name.
const BUILT_IN: &str = "BuiltInMicrophoneDevice";

/// An open microphone. It records until it is dropped.
struct Ear {
    input: Receiver<Vec<f32>>,
    failed: Receiver<Failure>,
    rate: i32,
    name: String,
    _stream: cpal::Stream,
}

impl Ear {
    fn open(device: &cpal::Device) -> Result<Self, Failure> {
        let supported = device.default_input_config().map_err(|_| "mic")?;
        let channels = usize::from(supported.channels());
        let (audio, input) = mpsc::sync_channel(128);
        let (error, failed) = mpsc::sync_channel(1);
        let overflow = error.clone();
        let mut health = StreamHealth::default();
        let stream = device
            .build_input_stream(
                supported.config(),
                move |data: &[f32], _: &_| {
                    let mono: Vec<f32> = data
                        .chunks_exact(channels)
                        .map(|f| f.iter().sum::<f32>() / channels as f32)
                        .collect();
                    if audio.try_send(mono).is_err() {
                        let _ = overflow.try_send("audio");
                    }
                },
                move |err| {
                    if let Err(reason) = health.check(Instant::now(), err.kind()) {
                        let _ = error.try_send(reason);
                    }
                },
                None,
            )
            .map_err(|_| "mic")?;
        stream.play().map_err(|_| "mic")?;
        Ok(Self {
            input,
            failed,
            rate: supported.sample_rate() as i32,
            name: device.description().map_or_else(|_| String::new(), |d| d.name().into()),
            _stream: stream,
        })
    }
}

/// The microphone of the computer, unless it is the chosen one already.
fn built_in(host: &cpal::Host, chosen: &cpal::Device) -> Option<Ear> {
    let is = |device: &cpal::Device| device.id().is_ok_and(|id| id.id() == BUILT_IN);
    if is(chosen) {
        return None;
    }
    Ear::open(&host.input_devices().ok()?.find(is)?).ok()
}

fn microphone(
    dir: &str,
    pause: u64,
    pieces: SyncSender<Piece>,
    read: Read,
    controls: Receiver<String>,
) -> Result<(), Failure> {
    let mut tapped = false;
    for cmd in controls.try_iter() {
        if cmd != "tap" {
            return Err(if cmd == "stop" { "silence" } else { "cancel" });
        }
        tapped = true;
    }
    let host = cpal::default_host();
    let device = host.default_input_device().ok_or("mic")?;
    // While macOS asks the user, opening does not return, and what is said then is not recorded.
    let (opens, waits) = mpsc::channel::<()>();
    thread::spawn(move || {
        if waits.recv_timeout(ASKING) == Err(mpsc::RecvTimeoutError::Timeout) {
            report(json!({"asking":true}));
        }
    });
    let mut ear = Ear::open(&device)?;
    drop(opens);
    let mut detector = Detector::new(dir, ear.rate, pieces.clone(), read.clone())?;
    report(json!({"listening":true,"microphone":ear.name}));
    let (mut spare, mut other) = (Spare::default(), None::<Ear>);
    let opened = Instant::now();
    let mut start = opened;
    let mut last = start;
    let mut peak = 0.0_f32;
    let mut recording = Recording::new(pause);
    let mut quiet = None;
    if tapped {
        recording.update(0, Event::Release);
    }
    loop {
        let mut ms = start.elapsed().as_millis() as u64;
        if ms > 300_000 {
            break;
        }
        if let Ok(reason) = ear.failed.try_recv() {
            return Err(reason);
        }
        match controls.try_recv() {
            Ok(cmd) if cmd == "stop" => break,
            Ok(cmd) if cmd == "tap" => {
                tapped = true;
                recording.update(0, Event::Release);
            }
            Ok(_) | Err(mpsc::TryRecvError::Disconnected) => return Err("cancel"),
            Err(mpsc::TryRecvError::Empty) => {}
        }
        let mut samples = ear.input.recv_timeout(Duration::from_millis(20)).ok();
        for level in samples.iter().flatten().map(|s| s.abs()) {
            peak = peak.max(level);
        }
        spare.hear(peak);
        if let Some(other) = &other {
            other.input.try_iter().for_each(|heard| spare.keep(&heard));
        }
        match spare.turn(opened.elapsed().as_millis() as u64) {
            Turn::Stay => {}
            Turn::Open => other = built_in(&host, &device),
            Turn::Drop => other = None,
            Turn::Switch(heard) => {
                if let Some(next) = other.take() {
                    report(json!({"microphone":next.name,"silent":ear.name}));
                    // the words so far are read as if they came now, and the time to speak begins anew
                    detector = Detector::new(dir, next.rate, pieces.clone(), read.clone())?;
                    ear = next;
                    samples = Some(heard);
                    (start, ms) = (Instant::now(), 0);
                    recording = Recording::new(pause);
                    if tapped {
                        recording.update(0, Event::Release);
                    }
                }
            }
        }
        let event = if let Some(samples) = samples {
            let active = detector.push(&samples, false)?;
            if active {
                quiet = Some(ms);
            }
            Event::Speech(active)
        } else {
            Event::Tick
        };
        recording.heard(read.heard());
        let stop = recording.update(ms, event);
        if recording.waiting() {
            quiet = None;
        }
        match stop {
            // no sound from any microphone is not the same as nobody speaking
            Some(Stop::NoSpeech) => return Err(if spare.heard() { "silence" } else { "mute" }),
            Some(_) => break,
            None => {}
        }
        if last.elapsed() >= Duration::from_millis(50) {
            let progress = if tapped {
                quiet.map_or(0.0, |at| (ms - at) as f32 / pause as f32)
            } else {
                0.0
            };
            report(json!({"level":peak,"quiet":progress}));
            last = Instant::now();
            peak = 0.0;
        }
    }
    if let Some(aside) = &other {
        aside.input.try_iter().for_each(|heard| spare.keep(&heard));
    }
    if let (Turn::Switch(heard), Some(next)) = (spare.stop(), other.take()) {
        report(json!({"microphone":next.name,"silent":ear.name}));
        detector = Detector::new(dir, next.rate, pieces.clone(), read.clone())?;
        detector.push(&heard, false)?;
        ear = next;
    }
    let Ear {
        input, failed, _stream, ..
    } = ear;
    drop(_stream);
    if let Ok(reason) = failed.try_recv() {
        return Err(reason);
    }
    report(json!({"finishing":true}));
    for samples in input.try_iter() {
        detector.push(&samples, false)?;
    }
    detector.push(&[], true)?;
    Ok(())
}

fn run() -> Result<String, Failure> {
    let (send, controls) = mpsc::channel();
    thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if send.send(line).is_err() {
                return;
            }
        }
        let _ = send.send("cancel".into());
    });
    let line = controls.recv_timeout(Duration::from_secs(300)).map_err(|_| "cancel")?;
    let request: Value = serde_json::from_str(&line).map_err(|_| "request")?;
    let dir = request["dir"].as_str().ok_or("request")?.to_owned();
    let (pieces, receive) = mpsc::sync_channel(16);
    let models = dir.clone();
    let read = Read::default();
    let told = read.clone();
    let worker = thread::spawn(move || {
        let result = decode(&models, receive, &told);
        told.words.store(true, SeqCst); // nothing more will be read, so a pause must not wait for it
        result
    });
    if let Some(file) = request["file"].as_str() {
        let wav = Wave::read(file).ok_or("file")?;
        let mut detector = Detector::new(&dir, wav.sample_rate(), pieces, read)?;
        for chunk in wav.samples().chunks(317) {
            detector.push(chunk, false)?;
        }
        detector.push(&[], true)?;
    } else if request["listen"] == true {
        let pause = request["pause"].as_u64().unwrap_or(DEFAULT_PAUSE_MS).clamp(500, 5000);
        microphone(&dir, pause, pieces, read, controls)?;
    } else {
        return Err("request");
    }
    let text = worker.join().map_err(|_| "decode")??;
    if text.is_empty() { Err("silence") } else { Ok(text) }
}

fn main() {
    match run() {
        Ok(text) => report(json!({"draft":text})),
        Err("cancel") => {}
        Err(error) => report(json!({"error":error})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_isolated_audio_overload_recovers_but_repeated_loss_stops_the_recording() {
        use cpal::ErrorKind::{PermissionDenied, StreamInvalidated, Xrun};
        let mut health = StreamHealth::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(health.check(at(0), Xrun), Ok(()));
        assert_eq!(health.check(at(50), Xrun), Ok(()));
        assert_eq!(health.check(at(1200), Xrun), Ok(()));
        assert_eq!(health.check(at(1300), Xrun), Ok(()));
        assert_eq!(health.check(at(1400), Xrun), Err("audio"));
        assert_eq!(health.check(at(1600), PermissionDenied), Err("mic"));
        assert_eq!(health.check(at(1700), StreamInvalidated), Err("audio"));
    }

    #[test]
    fn overlapping_previews_never_change_the_sent_text() {
        let mut text = String::new();
        assert_eq!(transcript(&mut text, "Hello", false), "Hello");
        assert_eq!(transcript(&mut text, "วา", true), "Hello วา");
        assert_eq!(transcript(&mut text, "วาจา", true), "Hello วาจา");
        assert_eq!(text, "Hello");
        assert_eq!(transcript(&mut text, "วาจาครับ", false), "Hello วาจาครับ");
        assert_eq!(text, "Hello วาจาครับ");
    }

    #[test]
    fn snapshots_skip_committed_audio_and_leave_the_final_cut_intact() {
        let mut history = History::default();
        history.append(&[0.1, 0.2, 0.3]);
        history.piece(0, &[0.1]);
        assert_eq!(history.snapshot(0), vec![0.2, 0.3]);
        assert_eq!(history.snapshot(2), vec![0.3]);
        assert_eq!(history.piece(2, &[0.3]), vec![0.2, 0.3]);
    }

    #[test]
    fn look_back_is_bounded_and_never_repeats_the_previous_piece() {
        let mut history = History::default();
        history.append(&vec![0.0; 12 * SAMPLE_RATE]);
        assert_eq!(history.recent.len(), 10 * SAMPLE_RATE);
        assert_eq!(history.piece(11 * SAMPLE_RATE, &[0.1, 0.2]).len(), SAMPLE_RATE / 2 + 2);
        assert_eq!(history.piece(11 * SAMPLE_RATE + 3, &[0.3]), [0.0, 0.3]);
    }
}
