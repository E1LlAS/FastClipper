<p align="center">
  <a href="https://github.com/E1LlAS/FastClipper/releases/latest"><img src="docs/img/111/fastclipper.svg" width="100%" alt="FastClipper"></a>
</p>

<h3 align="center">Automatic clips from Twitch,&nbsp;Kick&nbsp;and&nbsp;YouTube</h3>
<p align="center">FastClipper checks context in recordings. On&nbsp;live&nbsp;streams, it reacts to chat, audio peaks and voice&nbsp;commands.</p>

<p align="center">
  <a href="https://github.com/E1LlAS/FastClipper/releases/latest/download/FastClipper.exe"><img src="docs/img/111/windows.en.svg" width="199" height="43" alt="Download FastClipper for Windows (EXE)"></a>
  <a href="README.md"><img src="docs/img/111/ru.svg" width="80" height="43" alt="Рус — Читать на русском"></a>
</p>
<p align="center">
  <a href="docs/guide.en.md">Get&nbsp;started</a> · <a href="docs/CHANGELOG.md#1122">v1.1.2.2&nbsp;(RU)</a> · <a href="https://t.me/FastClipperApp">Telegram</a>
</p>

<p>
  <a href="docs/img/live-clips.webp">
    <picture>
      <source media="(prefers-reduced-motion: reduce)" srcset="docs/img/live-clips.webp">
      <img src="docs/img/library-demo.webp" width="100%" alt="A new live clip appears in the library. Open the full-size library screenshot.">
    </picture>
  </a>
</p>

<details>
<summary><b>How FastClipper picks highlights</b></summary>

<p>On live streams, FastClipper detects bursts of chat activity and sudden jumps in volume. The Russian voice command “Клип!” (“Clip!”) can save even a quiet moment. You choose how many seconds to keep before and after the event.</p>

<p><a href="docs/img/live-settings.webp"><img src="docs/img/live-settings.webp" width="100%" alt="Auto clip settings for chat activity, audio levels and voice commands."></a></p>

<p>In recordings, FastClipper looks for pauses to avoid cutting off a sentence or a reaction. Speech recognition helps it find where a sentence starts and ends. If a clip starts with an answer, Qwen can help include the question too.</p>

<p>Click a peak on the heatmap to preview that moment.</p>

<p><a href="docs/img/activity-map.webp"><img src="docs/img/activity-map.webp" width="100%" alt="Recording heatmap with audio peaks and the selected time range."></a></p>

</details>

<h3>One clip, two formats</h3>

<p>Frame the <b>9:16</b> and <b>16:9</b> versions separately, then export both at once.</p>

<p><a href="docs/img/vertical-editor.webp"><img src="docs/img/vertical-editor.webp" width="100%" alt="The original game and webcam footage on the left and the vertical 9:16 preview on the right."></a></p>

<h3>Automatic captions</h3>

<p>TinyASR transcribes speech offline. Adjust the text and timing of each caption. <a href="docs/speech.en.md">Compare&nbsp;with&nbsp;Whisper</a></p>

<p><a href="docs/img/auto-captions.webp"><img src="docs/img/auto-captions.webp" width="100%" alt="A vertical preview with captions next to controls for editing the words and timing."></a></p>

<p align="center">And lots n lots more...</p>

<hr>

<p align="center">
  <sub><a href="docs/guide.en.md">User guide</a> · <a href="docs/build.en.md">Build from source</a> · <a href="https://github.com/E1LlAS/FastClipper/issues/new/choose">Support</a> · <a href="LICENSE">License</a></sub><br>
  <sub>© 2026 <a href="https://github.com/E1LlAS">Elias</a> and <a href="https://github.com/modafinil7">modafinil7</a>. All rights reserved.</sub>
</p>
