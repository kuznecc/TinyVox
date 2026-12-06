<p align="center">
  <img src="docs/icon.png" width="128" alt="TinyVox icon">
</p>

<h1 align="center">TinyVox</h1>

<p align="center">
  <b>Offline dictation for macOS that lives in the notch.</b><br>
  Hold a key, speak, let go — the text lands in whatever field you're typing in.<br>
  Works with no internet connection: speech is recognized right on your Mac by <a href="https://github.com/dkaraush/tinyasr">TinyASR</a>.<br>
  No cloud, no account, no subscription.
</p>

<p align="center">
  <img src="docs/island.png" width="760" alt="The TinyVox island under the notch, showing words as they are spoken">
</p>

> **Hold-only fork** of [Eugene Surkov's TinyVox](https://github.com/esurkov1/TinyVox), modified on 2026-12-06 to remove tap-to-record.

> **Need it on a server?** [**TinyVox Server**](https://github.com/esurkov1/tinyvox-server) is the same engine behind HTTP: send an audio or video file, get its text with a timestamp for every word. One Docker image, 20 languages, still fully offline.

## Why TinyVox

- **Fully offline.** Download a speech model once (30–37 MB) and TinyVox never needs the internet again: on a plane, off the grid, behind a corporate firewall. There is no server to be down, slow or rate-limited.
- **Private by design.** Because nothing goes online, your audio and text never leave your Mac. No one can read, store or train on what you say.
- **Fast.** The model loads in about 0.2 s at launch. When you let go of the key, the final pass takes 50–100 ms, so the text is there before you look for it (Apple M2 Max).
- **Tiny.** A 1 MB native Rust binary: no Electron, no web view, no Python. The download is a 2.8 MB disk image; the model you choose adds 30–37 MB.
- **Works everywhere.** Chats, mail, notes, code editors, browsers: anything that accepts paste.
- **Live feedback.** A Dynamic Island–style shape grows out of the notch and shows your words as you speak. On displays without a notch, it hangs from the top edge.
- **20 languages.** 11 models covering English, Russian, Ukrainian, Spanish, Italian, Portuguese, French, German, Chinese, Arabic (with 11 dialects), Hindi, Urdu, Marathi, Turkish, Azerbaijani, Persian, Khmer, Indonesian, Malay and Uzbek.

## Install

Requires **macOS 13 or later** on **Apple Silicon** (M1 or newer).

1. Download `TinyVox.dmg` from the [latest release](https://github.com/kuznecc/TinyVox/releases/latest) and drag TinyVox into **Applications**.
2. Open it. TinyVox isn't signed with a paid Apple Developer ID, so macOS blocks the first launch: open **System Settings → Privacy & Security**, scroll down and click **Open Anyway**.
3. Pick a speech model in the window that appears. It downloads once and then works offline.
4. Allow **Accessibility** (to read the dictation key and paste text) and **Microphone** (asked on your first dictation).

TinyVox adds itself to your login items on first launch from Applications, so it's there after every restart. You can remove it in **System Settings → General → Login Items**; it won't add itself again.

## Use

| Action | What happens |
|---|---|
| **Hold** right ⌥ Option, speak, **release** | Your words are pasted into the focused field |
| **Tap** the key | Nothing happens |
| **Esc** while dictating | Cancel. The Esc doesn't reach the app underneath |

Dictation starts once the key has been held for 0.18 s with no other key pressed, so shortcuts like ⌥-letter or ⌘C never switch the microphone on.

The waveform icon in the menu bar holds everything else:

- **Key**: right or left ⌥ Option, right or left ⌘ Command, ⌃ Control, or Fn.
- **Model**: your downloaded models, and the ones you can still download, with their sizes.
- **Preferred language**: optional tiebreaker among the selected model's languages.
- **About TinyVox**: version, license and a link to this repository.

> If you choose **Fn**, set **System Settings → Keyboard → Press 🌐 key to** → **Do Nothing**, or macOS will open the emoji picker along with every dictation.

## Models and languages

| Model | Languages | Download |
|---|---|---|
| `en-ru-uk` | English, Russian, Ukrainian | 33 MB |
| `en-es-it-pt` | English, Spanish, Italian, Portuguese | 32 MB |
| `fr-de` | French, German | 32 MB |
| `zh` | Chinese (Simplified, Traditional) | 37 MB |
| `ar` | Arabic (standard + 11 dialects) | 31 MB |
| `hi-mr-ur` | Hindi, Marathi, Urdu | 32 MB |
| `tr-az` | Turkish, Azerbaijani | 31 MB |
| `en-fa` | English, Persian | 30 MB |
| `en-km` | English, Khmer | 30 MB |
| `id-ms` | Indonesian, Malay | 31 MB |
| `uz` | Uzbek (Latin, Cyrillic, mixed) | 34 MB |

The list in the app is read live from the TinyASR repository, so new models show up without an update. Word error rates for each language are in the [TinyASR README](https://github.com/dkaraush/tinyasr#models).

**How the language is chosen.** TinyVox uses all languages supported by the selected model, with no preference from macOS. In the menu bar, **Preferred language** defaults to **None**. Choose a language to give it an edge when TinyASR's scores are close, without turning off any other language. Changes apply to the next dictation and are remembered separately for each model. Each additional language costs another pass, and similar languages can still be confused.

## Offline and private

- Speech is recognized on-device by TinyASR. Once a model is downloaded, TinyVox works with Wi-Fi off. Nothing you say is stored or sent anywhere.
- The microphone is on only while you dictate; macOS shows its orange indicator meanwhile.
- Network use is limited to models. At launch TinyVox asks the GitHub API for the model list once, so the **Model** menu can offer new ones; offline, it skips this and works as usual. The model you pick is downloaded from the TinyASR repository. No analytics, no telemetry, no update checks.
- Text is inserted through the clipboard: TinyVox puts the text there, presses ⌘V, and half a second later puts your previous clipboard back, unless you copied something new in the meantime.

## Build from source

You need an Apple Silicon Mac with macOS 13+, the Xcode Command Line Tools (`xcode-select --install`) and Rust 1.88+ ([rustup](https://rustup.rs)).

```sh
git clone https://github.com/kuznecc/TinyVox.git
cd TinyVox
scripts/bundle.sh       # → dist/TinyVox.app
scripts/release.sh      # → dist/TinyVox.dmg
```

`bundle.sh` builds the release binary and assembles the app. It also downloads the Silero voice detector (2 MB) from the pinned TinyASR commit and verifies its checksum. Finally it signs the app with a local self-signed identity, which it creates once in your login keychain. macOS ties the Accessibility and microphone permissions to the signature; an ad-hoc signature would change on every build and reset them.

To see logs, launch from a terminal: `open --stderr /tmp/tinyvox.log /Applications/TinyVox.app`.

The app icon is drawn in code: `swift scripts/icon.swift` regenerates `assets/AppIcon.icns`.

## How it works

```
key held ─▶ microphone (cpal) ─▶ mono 16 kHz ─▶ TinyASR session ─▶ live text in the island
key up   ─▶ final full-context pass ─▶ clipboard + ⌘V ─▶ previous clipboard restored
```

TinyASR streams a Zipformer2 transducer while you speak. It re-decodes the open sentence with full context at pauses, and uses Silero VAD and an end-of-turn head to find sentence ends. TinyVox runs it on 4 threads at user-interactive priority, with beam search (width 4) for the full-context passes.

| File | What it does |
|---|---|
| `src/main.rs` | App state: key presses → dictation, model loading, first-launch flow |
| `src/engine.rs` | Recognition thread: loads a model, runs one TinyASR session per dictation |
| `src/audio.rs` | Default microphone → mono → windowed-sinc resampling to 16 kHz |
| `src/hotkey.rs` | Global keyboard tap: the dictation key and Esc |
| `src/hud.rs` | The island: drawn with AppKit, spring animation, scrolling transcript |
| `src/paste.rs` | Clipboard + ⌘V, clipboard restore, Accessibility check |
| `src/models.rs` | Model catalog from GitHub, download and unpacking (system `curl` and `gunzip`) |
| `src/tray.rs` | Menu bar icon and menu, preferences, About |
| `src/login.rs` | Login item on first launch |
| `vendor/tinyasr` | TinyASR source based on [`5144cc9`](https://github.com/dkaraush/tinyasr/tree/5144cc9dc6251fc6f451d59f3431e1664ab07fc3), with an opt-in language scoring bonus, without models |

## Limitations

- **Apple Silicon only.** Intel Macs aren't supported (macOS is dropping Rosetta).
- **Not notarized.** The first launch needs "Open Anyway" (see [Install](#install)).
- **Paste-based.** The rare app that ignores ⌘V won't receive text.

## License

TinyVox is free software under the [GNU General Public License v3.0 or later](LICENSE), because it is built on TinyASR, which uses the same license.

It stands on the work of others:

- [**TinyASR**](https://github.com/dkaraush/tinyasr) by dkaraush: the recognition engine and models, GPL-3.0-or-later.
- [**YODAS v3**](https://huggingface.co/datasets/espnet/yodas3) by ESPnet, CC BY 3.0: the data the models were trained on. Per-source attribution is in the dataset card.
- [**Silero VAD**](https://github.com/snakers4/silero-vad), MIT: voice activity detection, bundled in the app.
- Rust crates, under MIT, Apache-2.0 or Zlib: [objc2](https://github.com/madsmtm/objc2) (AppKit, Core Graphics, ServiceManagement bindings), [cpal](https://github.com/RustAudio/cpal) (audio input) and [serde_json](https://github.com/serde-rs/json).

Also by the same author: [**TinyVox Server**](https://github.com/esurkov1/tinyvox-server), offline speech recognition over HTTP.
