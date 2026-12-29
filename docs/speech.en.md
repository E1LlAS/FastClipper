# Speech recognition in FastClipper

[Home](../README.en.md) · [User guide](guide.en.md) · [Русский](speech.md)

**TinyASR** is the default. FastClipper installs the bundled 46.2 MB component offline on first launch if AI features are enabled. It supports Russian, English and Ukrainian, detects the language and separates speech from silence. Removing it in **Settings → AI models** keeps it off until you reinstall it there.

**Whisper large-v3-turbo Q5_0** is optional. Click the grey **Whisper** button to open Settings, then **Install** to download the 574 MB model and its runtime. If you already have one part, install only the missing one. Updates preserve an existing preference for Whisper voice commands.

Hover over **?** next to the models in the captions panel for a quick comparison. Click to keep it open and click outside to dismiss. The comparison is also available in recording transcription, live settings and the model list.

FastClipper uses TinyASR to suggest clip titles, refine clip boundaries and transcribe speech for scoring. If you remove TinyASR and have Whisper installed, Whisper handles those tasks. **Qwen** scores the clip. Processing time is shown after transcription. Measuring word errors requires a reference transcript.

## Measurements

These results come from a small Russian-language sample. Timing and recognition quality will vary with the hardware, voice and background noise.

| Sample | Words | TinyASR time | Word errors | Whisper time | Word errors |
| --- | ---: | ---: | ---: | ---: | ---: |
| Stream excerpts, 45.8 s | 78 | 1.60 s | 11 | 1 min 53 s | 21 |
| Synthesized speech, 61.9 s | 107 | 2.15 s | 3 | 3 min 25 s | 2 |
| Same sample with noise | 107 | 2.85 s | 7 | 2 min 48 s | 1 |

The previous fast model took 23.27 seconds with three errors on the clean sample and 17.66 seconds with four errors on the noisy sample. A separate timing-only run of five longer excerpts, 145.37 seconds in total, took 6.69 seconds with TinyASR, 40.68 with the previous model and 423.78 with Whisper.

## Method

- Each model ran once per recording on the same Windows x64 setup. Timing started with a prepared WAV file and ended when the process exited. Audio extraction, downloads and video export were excluded.
- Ten stream excerpts were transcribed by ear. A separate clean sample used ten sentences read by Microsoft Irina. The noisy copy added filtered noise and clicks at a +6 dB signal-to-noise ratio.
- Both models received the same 16-bit, 16 kHz mono PCM WAV input with Russian selected. Whisper used DTW word timestamps. TinyASR used its built-in timestamps.
- One error means a word substitution, deletion or insertion. The comparison counts the minimum number of edits, ignores case and punctuation and treats “ё” as “е”. It keeps digits as digits and does not normalize colloquial forms.

[TinyASR source](https://github.com/dkaraush/tinyasr) · [Telegram models](https://huggingface.co/TelegramMessenger/TinyASR) · [whisper.cpp](https://github.com/ggml-org/whisper.cpp)
