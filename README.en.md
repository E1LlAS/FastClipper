<p align="center">
  <a href="https://github.com/E1LlAS/FastClipper/releases/latest"><img src="docs/img/111/fastclipper.svg" width="100%" alt="FastClipper"></a>
</p>

<h3 align="center">Automatic highlights from Twitch, Kick and YouTube streams</h3>
<p align="center">FastClipper saves a clip when chat lights up, the audio peaks or someone says “Клип!” (Russian for “Clip!”).</p>

<p align="center">
  <a href="https://github.com/E1LlAS/FastClipper/releases/latest/download/FastClipper.exe"><img src="docs/img/111/windows.en.svg" width="204" height="44" alt="Download FastClipper for Windows (EXE)"></a>
  <a href="README.md"><img src="docs/img/111/ru.svg" width="82" height="44" alt="Рус — Читать на русском"></a>
</p>
<p align="center">
  <a href="docs/guide.en.md">Get started</a> · <a href="docs/CHANGELOG.md#1122">Version 1.1.2.2 (RU)</a> · <a href="https://t.me/FastClipperApp">Telegram</a>
</p>

<p>On first launch, click <b>Download and start</b> to install any missing video tools. FastClipper verifies FFmpeg, FFprobe, FFplay and yt-dlp in its own profile. You can add AI models later under <b>Settings</b>.</p>

<p>To edit a video from your PC, choose <b>Open file → Full recording → Open in editor</b>. Trim the video, click <b>Export MP4</b> and check the estimated size and destination. After export, choose <b>Queue → Show in folder</b>.</p>

<p>Paste a clip, recording, channel or video link on the <b>New clip</b> screen or in <b>Clips</b>. FastClipper shows what will happen before you confirm. Hover over a thumbnail for a muted preview, or over the score for a breakdown.</p>

<p>Choose <b>Review</b> in the library. Press Right to keep a clip or Left to skip it. On the results screen, choose <b>Template &amp; export</b> to preview the edits, captions and audio before exporting your picks.</p>

<p>
  <a href="docs/img/live-clips.webp">
    <picture>
      <source media="(prefers-reduced-motion: reduce)" srcset="docs/img/live-clips.webp">
      <img src="docs/img/library-demo.webp" width="100%" alt="A new stream highlight appears in the clip library. Double-clicking it opens the editor.">
    </picture>
  </a>
</p>

<details>
<summary><b>How Fastik picks highlights</b></summary>

<p>Choose which signals to watch and how many seconds to keep before and after each event.</p>

<p><a href="docs/img/live-settings.webp"><img src="docs/img/live-settings.webp" width="100%" alt="Automatic clip settings for chat activity, audio levels and voice commands."></a></p>

<p>For a recorded stream, click a peak on the heatmap to preview the moment. You can have Qwen score the candidates before saving them. If several clips cover the same moment, open <b>All versions</b> to compare them.</p>

<p><a href="docs/img/activity-map.webp"><img src="docs/img/activity-map.webp" width="100%" alt="A recording heatmap with audio peaks and the selected time range."></a></p>

</details>

<h3>One edit, two formats</h3>

<p>Frame each scene separately, then choose <b>Two files · 9:16 and 16:9</b> to export both a vertical clip and a widescreen version.</p>

<p><a href="docs/img/vertical-editor.webp"><img src="docs/img/vertical-editor.webp" width="100%" alt="The original game and webcam footage on the left and the vertical 9:16 preview on the right."></a></p>

<h3>Automatic captions</h3>

<p>Telegram’s <b>TinyASR</b> comes with FastClipper and transcribes speech offline. For noisy recordings, you can also install Whisper. <a href="docs/speech.en.md">Compare the models</a></p>

<p>Use <b>Safe zones</b> to see where TikTok, Shorts or Reels controls might cover your captions.</p>

<p><a href="docs/img/auto-captions.webp"><img src="docs/img/auto-captions.webp" width="100%" alt="A vertical preview with captions next to controls for editing the words and timing."></a></p>

<hr>

<p align="center">
  <sub><a href="docs/guide.en.md">User guide</a> · <a href="docs/build.en.md">Build from source</a> · <a href="https://github.com/E1LlAS/FastClipper/issues/new/choose">Support</a> · <a href="LICENSE">License</a></sub><br>
  <sub>© 2026 <a href="https://github.com/E1LlAS">Elias</a> and <a href="https://github.com/modafinil7">modafinil7</a>. All rights reserved.</sub>
</p>
