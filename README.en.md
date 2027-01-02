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
  <a href="docs/guide.en.md">Get&nbsp;started</a> · <a href="docs/CHANGELOG.md#113">v1.1.3&nbsp;(RU)</a> · <a href="https://t.me/FastClipperApp">Telegram</a>
</p>

<p>
  <a href="docs/img/live-clips.webp">
    <picture>
      <source media="(prefers-reduced-motion: reduce)" srcset="docs/img/live-clips.webp">
      <img src="docs/img/library-demo.webp" width="100%" alt="A new live clip appears in the library. Open the full-size library screenshot.">
    </picture>
  </a>
</p>

<h3 align="center">What FastClipper can do</h3>

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <a href="docs/img/113/replay.png"><img src="docs/img/113/replay.png" width="100%" alt="Live player with a rewind bar, synced chat and a button to save 30 seconds."></a><br>
      <b>Live replay</b><br>
      Save 30 or 60 seconds without OBS.
    </td>
    <td width="50%" align="center" valign="top">
      <a href="docs/img/activity-map.webp"><img src="docs/img/activity-map.webp" width="100%" alt="A recording timeline with audio peaks and a selected time range."></a><br>
      <b>Activity map</b><br>
      Click a peak to jump to it in the recording.
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <a href="docs/img/113/score.png"><img src="docs/img/113/score.png" width="100%" alt="A breakdown of why a clip scored 81 out of 100."></a><br>
      <b>Clip scores</b><br>
      Hover over a score to see the breakdown.
    </td>
    <td width="50%" align="center" valign="top">
      <a href="docs/img/113/chat.png"><img src="docs/img/113/chat.png" width="100%" alt="Three selected messages in the bubble style over a vertical video."></a><br>
      <b>Chat on screen</b><br>
      Pick messages and one of three styles.
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <a href="docs/img/vertical-editor.webp"><img src="docs/img/vertical-editor.webp" width="100%" alt="Game and webcam framing on the left and a vertical preview on the right."></a><br>
      <b>Two formats</b><br>
      Export 9:16 and 16:9 in one go.
    </td>
    <td width="50%" align="center" valign="top">
      <a href="docs/img/113/translation.png"><img src="docs/img/113/translation.png" width="100%" alt="The preview shows Russian and English captions at the same time."></a><br>
      <b>Caption translation</b><br>
      Show one language or both.
    </td>
  </tr>
</table>

<details>
<summary><b>How FastClipper picks highlights</b></summary>

<p>On live streams, FastClipper detects bursts of chat activity and sudden jumps in volume. The Russian voice command “Клип!” (“Clip!”) can save even a quiet moment. You choose how many seconds to keep before and after the event.</p>

<p>In recordings, FastClipper looks for pauses to avoid cutting off a sentence or a reaction. Speech recognition helps it find where a sentence starts and ends. If a clip starts with an answer, Qwen can help include the question too.</p>
</details>

<p align="center">And lots n lots more...</p>

<hr>

<p align="center">
  <sub><a href="docs/guide.en.md">User guide</a> · <a href="docs/build.en.md">Build from source</a> · <a href="https://github.com/E1LlAS/FastClipper/issues/new/choose">Support</a> · <a href="LICENSE">License</a></sub><br>
  <sub>© 2026 <a href="https://github.com/E1LlAS">Elias</a> and <a href="https://github.com/modafinil7">modafinil7</a>. All rights reserved.</sub>
</p>
