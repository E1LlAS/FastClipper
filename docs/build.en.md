# Build FastClipper from source

[Home](../README.en.md) · [User guide](guide.en.md) · [Русский](build.md)

To use FastClipper without building it, download the [Windows executable](https://github.com/E1LlAS/FastClipper/releases/latest/download/FastClipper.exe).

Install [stable Rust](https://rustup.rs) with Rust 2024 edition support and Visual Studio Build Tools with **Desktop development with C++**. From the repository root in PowerShell, run the following commands.

```powershell
$env:CARGO_TARGET_DIR = "C:\fc-target"
cargo build --release --locked
```

The executable is at `C:\fc-target\release\fastclipper.exe`. The short target path helps avoid linker error LNK1104 on Windows.

## Building for distribution

Rust diagnostics can include your username and local source paths. To remap them, open a fresh PowerShell session in the project root. Add your Cargo cache to the list if it lives outside your home directory.

```powershell
$env:CARGO_TARGET_DIR = "C:\fc-target"
$paths = @($env:USERPROFILE, $env:CARGO_TARGET_DIR, $PWD.Path)
$flags = foreach ($path in $paths) {
    "--remap-path-prefix=$path=/build"
    "--remap-path-prefix=$($path.Replace('\','/'))=/build"
}
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
cargo build --release --locked
```

These flags affect paths recorded by the compiler. Check the finished executable and archive contents separately before distributing them.

## Local speech recognition

To include the offline installer, set `$env:FC_TINYASR_CLI` to the full path of a separate `tinyasr-cli.exe` before running Cargo. The build verifies its file size and SHA-256 against [the pinned values](../src/subs/tiny_release.rs). You can also place the same verified file at `speech-tools/tinyasr-cli.exe` beside FastClipper. The recognizer runs in a separate process and exchanges WAV and JSON files with the app.

The [source for tinyasr-cli](https://github.com/E1LlAS/FastClipper/tree/2a2ffba9b3f979ca98a8edaee21afe74289b186f) includes the lockfile, libraries, models, licenses and build instructions. If you rebuild the recognizer, verify the binary and update both constants in `src/subs/tiny_release.rs`. Keep the integrity check enabled. See the [speech model comparison](speech.en.md) for measurements.

Standard source builds skip same-version patches. See [signed updates (RU)](../tools/signed-updates.md) for release builds that use a separate build number and signature verification.

<details>
<summary><b>Diagnostics and source layout</b></summary>

Use a separate test profile for UI checks. Setting `FC_TEST` chooses a screenshot directory. It does not isolate your settings and clip library. Some diagnostic commands connect to the services they check.

```powershell
.\fastclipper.exe --selftest report.txt
.\fastclipper.exe --kicktest channel output
.\fastclipper.exe --movietest "file-or-URL" report.txt
.\fastclipper.exe --ytrun "YouTube-URL" report.txt
.\fastclipper.exe --edittest video.mp4 output
.\fastclipper.exe --nettest report.txt
```

| Under `src/` | Responsibility |
| --- | --- |
| `main.rs`, `app.rs` | Startup, command-line options, window and tabs |
| `editor_ui.rs`, `edit.rs` | Editor controls and FFmpeg rendering |
| `engine.rs`, `score.rs` | Background work, highlight scores and clip boundaries |
| `twitch.rs`, `kick.rs` | Platform integrations |
| `subs.rs`, `subs/tiny.rs` | Local transcription, word timestamps and suggested titles |
| `upscale.rs`, `camfind.rs` | Real-ESRGAN and webcam detection |
| `proxy.rs`, `update.rs` | Windows proxy settings and release checks |
| `ff.rs`, `extra.rs`, `player.rs`, `audio.rs` | FFmpeg, yt-dlp, playback and audio |
| `paint.rs`, `w.rs`, `store.rs` | Text rendering, controls and settings |
| `selftest.rs` | UI checks |

`tools/notices.py` collects dependency licenses in `THIRD-PARTY-NOTICES.txt`.

</details>
