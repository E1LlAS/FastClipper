# tinyasr-cli

Standalone offline transcription program for Windows x64, licensed under GPL-3.0-or-later. Input is a 16 kHz mono PCM16 WAV. Output goes to standard output as UTF-8 text, JSON with word timestamps or SRT. The program does not use a network, app configuration, or an external server.

## Build and run

Use stable Rust 2024 edition for x86_64-pc-windows-msvc, MSVC C++ Build Tools, and Windows SDK. Run these commands from the directory containing Cargo.toml. The packages under third-party are selected by .cargo/config.toml.

    cargo test --offline --locked
    cargo build --offline --locked --release
    .\target\release\tinyasr-cli.exe --help
    .\target\release\tinyasr-cli.exe --file .\example.wav --language ru --threads 3 --format json

If needed, convert a local recording first.

    ffmpeg -i recording.mp4 -vn -ac 1 -ar 16000 -c:a pcm_s16le example.wav

Languages in this package are Russian, English and Ukrainian. Use ru, en, uk or auto. The --stream option processes a file incrementally. This is a regular independent CLI. FastClipper uses complete windows and the standard JSON mode. File hashes vary by toolchain and build environment.

## Source and notices

The standalone command-line frontend and WAV reader are in src. The upstream library and three compressed model files are in vendor/tinyasr. The build script checks each model digest before use. The CLI release included with this build has SHA-256 5b8e2f4bfb027049ec8a430bd43ea53bfe0242429b1d590ff62f53deb1031365.

- [TinyASR source](https://github.com/dkaraush/tinyasr/tree/39021c5372df3d311c9968583c60331e03ab097b) and [model family](https://huggingface.co/TelegramMessenger/TinyASR). GPL-3.0-or-later. See LICENSE and vendor/tinyasr/README.md for the original credits and training dataset information.
- [Silero VAD](https://github.com/snakers4/silero-vad). MIT. See LICENSE-Silero-VAD.txt.
- Each vendored Rust crate retains its manifest, notices and license files. See third-party.
