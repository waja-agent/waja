# M0 results

Dated 2026-12-18. Three throwaway programs in `spikes/` (not in git) on an Apple M4 with macOS 27.2.1, Rust 1.100.1, Rune `9abba7e5047e649493a4cfd80df465f4b9054398`. The checks by hand were made by the user on 2026-12-19; what is still open says so.

| | Question | Answer so far |
| --- | --- | --- |
| (a) | An island over the notch with Rune | passes, measured and by hand |
| (b) | Thai speech to text in a child program | the microphone reaches a child program; one fault found and its cause proved; the fix was not tried with a real voice |
| (c) | The same page in a browser, in Thai | passes, with a real keyboard too |

## (a) The island

Measured:

- Rune builds with Rust 1.100.1, though it pins 1.99.1. First build 151 s, then about 5 s. The program is 49 MB with the default features.
- The notch read from `NSScreen` is 179 x 32 points. `NSScreen::main_screen` and `screens` in `rune-objc` are `unsafe fn` (main thread only); the three functions that give the size of the notch are safe.
- Alt+Space registers, with press and release (`App::global_shortcut_hold`).
- At rest with an overlay of 1180 x 840 that takes clicks only on the black shape (`OverlayInput::Regions`): 1.5 to 1.7% CPU, 46 MB, because the event loop follows the pointer. With the overlay as large as the notch at rest (`OverlayInput::All`), and grown when the pointer comes: 0.0% CPU, 15 MB.

Names that work: `App::windowless`, `App::accessory`, `App::overlay`, `OverlaySpec::{options, macos_level, on_key, on_focus, on_created}`, `OverlayHandle::{show, update, resize, set_input}`, `AppHandle::{place, open, update, take_shortcut_errors}`, `El::{hit, on_hover_change, on_press, motion, clip_x, clip_y, absolute}`.

By hand, on 2026-12-19, all six pass:

1. With the island on the screen, typing goes on in Notes.
2. `ที่นี่ น้ำ กตัญญู ๑๒๓` typed into the island arrives whole, and Notes stays the app in front.
3. Menus and windows beside the black shape take clicks while the island is large.
4. The island is there and works above a full screen Safari and in every Space.
5. Alt+Space shows that it is held and that it is released. The log has both, twice.
6. Growing into the window and closing it runs smoothly, and the island stays.

After nine minutes of use: 0.0% CPU at rest, 57 MB.

## (b) Speech

Model `icefall-asr-gigaspeech2-th-zipformer-2024-06-20`, int8, 2 threads, crate `sherpa-onnx` 2.0.4.

| File | Length | Decoding | Text |
| --- | --- | --- | --- |
| 0.wav | 4.23 s | 79 ms | one word wrong: เพนกวิน read as แนนกวิน |
| 1.wav | 6.55 s | 116 ms | นะฮะ for ล่ะฮะ |
| 2.wav | 5.09 s | 91 ms | ๑๐ for สิบ |

- Loading takes 963 ms, the most memory 656 MB, the program 29 MB. The goal was 500 ms for 5 s of speech.
- Decoding takes about 2% of the length of the speech. So the piece that is being spoken can be decoded again while it goes on, and text can show before the pause, though the model is not a streaming one. To be tried in M2.
- The model writes sara am as two characters (U+0E4D U+0E32). They have to become U+0E33 before the text is compared or sent.
- The build script of `sherpa-onnx-sys` downloads its native library without a checksum. We fetch it ourselves, check the digest of the release (`sherpa-onnx-v2.0.4-osx-arm64-static-lib.tar.bz2`, `9ad41dac6b0dec78a6750a494eb596c9eadce91e0f232bfe1b361b1ced7cd25e`) and set `SHERPA_ONNX_LIB_DIR`.

To pin in M2 (SHA-256): `tokens.txt` `dd5fc99e7251a7dff28d459d812607c6dd4a3acfd248bdd8d869a5c251fc44f5`, `silero_vad.int8.onnx` `c36d490aff5ab924ca6c7aeec4d8f6bd3d22db6fa17611b9c5b17eae58ac3a20`. Those of the three model files are in the plan and match.

By hand, on 2026-12-19, read aloud by the user with the built-in microphone, two runs of 60 s:

- **A child program gets the microphone** of the app that started it: 1 channel, 48 kHz, highest level 0.12.
- Decoding is fast here too: 8.2 s of speech in 178 to 185 ms.
- Long Thai sentences come out nearly whole. Short words can turn into others, also into ones that change the meaning: ลบ became ครบ, คุณ became คน, เว้นราวสองวินาที became เป็นราว๒นาที.
- English words inside Thai are weak: "Run" and "mac" were lost.
- **The first word of nearly every piece was lost** (เปิดชีต became ชีส, หาไฟล์ became ไฟล์, ประโยค became โยค).

Cause and fix of the last point, measured with six sentences of the system's Thai voice at the loudness of this microphone, cut by the voice detector as in the program:

| What the model gets | First word right |
| --- | --- |
| the piece as the detector cuts it | 0 of 6 |
| the 0.1 s before it too | 2 of 6 |
| the 0.3 s before it too | 4 of 6 |
| the 0.5 s before it too | 5 of 6 |
| 0.3 s of silence ahead of the piece | 6 of 6 |

So the sound is not cut off; the model needs a moment of silence before the first word.

Open: the fix with a real voice, and under which name macOS asks for the microphone. Both belong to M2 and do not hold up M1b.

## (c) The web

One `view` in a program and in the browser, with Anuphan embedded.

- Thai lines break between words, and stacked vowels and tone marks sit right (ปั้น, น้ำ, ผู้ใหญ่, กตัญญู), the same in both.
- In Chromium 156 with WebGPU: Thai typed into the field arrives whole, Backspace takes one character at a time, Enter sends the same text. The text was put in by automation, not by a keyboard. No errors in the console.
- Markdown (bold, list, link, code) is drawn by `rune-kit` with the feature `markdown`.
- Size of `app_bg.wasm`: 21.9 MB (8.5 MB with gzip) as it comes; 18.0 MB (7.0 MB) with the `--size` option; 16.2 MB (6.2 MB) with `--size` and only the features `accessibility`, `cpu-boot`, `layer-effects`, `partial-damage`, `retained-paint`, `text-edit`, `text-full`, `virtual-list`, `wgsl-compiler`. From this computer, as M4 plans it, the size does not matter; over a network it would.
- **Turning features off breaks Thai without an error.** With that short list the lines break only at spaces and code loses its monospace font. The breaking of words in the browser comes with the feature `web-browser`, which is on by default.

By hand, on 2026-12-19, in one browser (the page was loaded once; Safari was asked for): typing Thai with a real keyboard, Backspace, Enter, pasting, and choosing a word with a double click all pass.

## What it means for the plans

- M1b Task 6 resizes the overlay: the notch at rest, the canvas when it is pointed at.
- M1b needs one place with `unsafe` for the list of screens, or another source for it. The design said none is needed.
- M1b starts with Rune's default features. Whoever turns one off looks at the pictures of a long Thai paragraph, in the browser too. The size of the web build gets a goal before M4.
- Rune stays: the island and the web pass, measured and by hand. M1b can start.
- M2 puts 0.3 s of silence ahead of every piece it gives to the model.
- The approved design sends what was said as soon as the key is released. A wrong word can turn one command into another, so showing the text first is the safer way. The user decides this before M2 is planned in detail.
- M2 needs a way for English words and names of programs, such as a list of the user's own words.
