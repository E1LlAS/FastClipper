# FastClipper for Windows

[Home](../README.en.md) · [Speech models](speech.en.md) · [Русский](guide.md)

## Make your first clip

1. Download [FastClipper.exe](https://github.com/E1LlAS/FastClipper/releases/latest/download/FastClipper.exe), open it and choose a folder for your videos. Click **Start** (Начать). You can skip the streamer name.
2. Drag a local video into the window. To work with a past stream, open **Recordings** (Записи), choose a video and click **Find highlights** (Найти моменты). Double-click a clip to edit it.
3. Set the start and end points, check the preview and click **Export MP4** (Экспорт MP4). The arrow next to it opens the other formats.
4. You can edit another clip during export. Open **Queue** (Очередь) at the top to check progress or open the output folder.

Choose English on first launch or go to **Settings → Appearance → Interface language**.

Click **Share** in the editor to export in the background while you write a title and description. On a finished clip, click **Share** to preview it, choose a cover frame and save it as a JPG. In this version, you upload the video manually.

If Windows reports a missing `MSVCP140.dll` or `VCRUNTIME140.dll`, install the [Microsoft Visual C++ v14 x64 runtime](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist?view=msvc-170). Video processing needs FFmpeg and FFprobe. If FastClipper reports a missing tool, follow its link to Settings, install the tool and click **Retry import**.

## Capture a live stream

Add a Twitch, Kick or YouTube channel. In **Settings → Live** (Настройки → Эфир), choose which signals to use and how much video to keep on each side of the event.

- **Chat and audio** work independently. If you get clips of gunfire without a reaction, reduce the weight of loudness. For recordings with a separate microphone track, select it for analysis.
- **YAMNet** can help distinguish game sounds from speech. Install the 7.5 MB model under **AI models** (Нейросети), enable loudness and turn on YAMNet under **Signals and highlight scoring**. It can still mistake a game character for the streamer.
- **Voice commands** listen to the entire stream, including guests. Enable **Сохранять по голосу в эфире** in the live clip settings, then try “Клип!” Repeated commands within 20 seconds produce one clip. The command detector listens for Russian phrases. Twitch clips are limited to one minute.

## Find highlights in a recording

Click a peak on the heatmap to preview the moment. To rank candidates before saving them, enable **Отбирать с Qwen до сохранения**. If the panel offers setup instead, follow it to install Qwen.

- Turn on **Захватить фразу и реакцию целиком** to include the full sentence and reaction. Speech recognition can extend both edges by up to eight seconds each. Qwen can also use nearby lines for context.
- To resume an interrupted analysis, open the same recording and click **Продолжить разбор**. FastClipper reuses the completed sections and processes the incomplete section again.
- In **Clips** (Клипы), open **Все эфиры** to pick a stream or group results by stream when multiple sources are available. **Все варианты** shows other versions of the same moment. Your originals stay in the library.

## Change the framing between scenes

1. Open **Frames** (Рамки) and choose **9:16**. Try **Webcam + game** (Вебка + игра) for the opening.
2. Move the playhead to the start of a reaction and click **New scene** (Новая сцена). Choose **Лицо крупно** for a close-up or select a region manually. The output aspect ratio stays the same throughout the clip.
3. Choose TikTok, Shorts or Reels under **View → Safe zones** (Вид → Безопасные зоны). Check that faces and captions clear the platform controls. Turn off **Интерфейс площадки** to leave only the outline. These guides disappear on export.
4. Choose **Два файла · 9:16 и 16:9** to queue two exports. If the second format has no custom layout, it keeps the full source frame. Preview both versions if you use blur.

## Insert another video on the same track

Open **Монтаж**, move the playhead to the insertion point and choose **Вставить видео**. The rest of the track moves to the right. To cut without adding video, use **Разделить**.

Drag the edges to trim the new section. You can also move it to the beginning or end, duplicate it or undo the change. Click **Применить** to apply. If you previously separated the voice from the background audio, run separation again on the new track. **Ctrl+Z** restores the previous track.

## Add captions

Under **Captions** (Субтитры), choose TinyASR or Whisper. Click **?** next to the model names for a [timing and error comparison](speech.en.md). TinyASR is bundled. Click the grey **Whisper** button, then **Install** (Установить) to add Whisper.

**Запикать мат** replaces sound in the selected intervals. To mask the corresponding text as well, enable **Скрывать слова в субтитрах**. Check the timing against the preview.

## Find drafts and exports

| Where | What you’ll find |
| --- | --- |
| **In progress** (В работе) | Drafts from the first edit onward, with the original clips and tracks. |
| **Ready** (Готовые) | Exported videos. Choose **В папке** to reveal a file. |
| **History** (История) | Projects you’ve opened in the editor. |

Reopen the draft to continue editing. The exported video stays unchanged. **Изменить границы** makes a new copy from the original recording without applying the edits. It preserves the first clip and its draft.

<details>
<summary><b>Save a replay from OBS Studio</b></summary>

1. Run OBS Studio 28 or later on the same PC. Under **Tools → WebSocket Server Settings**, enable the server and check the port and password.
2. Under **Settings → Output**, enable Replay Buffer and choose a duration, for example 60 seconds. Apply the changes.
3. In FastClipper, open **Settings → OBS Studio**, enter the port and password, and connect. Click **Start buffer** if needed.
4. After the moment you want to keep, click **OBS · Сохранить 60 с**. Open the clip from the notification or the Clips tab. A buffer that has been running for 20 seconds can only save those 20 seconds.

You can save a replay without going live. Configure automatic replays, the shortcut and the toolbar button separately under **Settings → OBS Studio**.

</details>

<details>
<summary><b>Work with movies, episodes and local folders</b></summary>

Open **Видео → Фильмы и сериалы**. Enter the original or Russian title, or paste a Kinopoisk or IMDb link. Choose the title, season, episode and audio.

- **В редактор** loads the video onto your computer. For a short scene choose **Отрывок**, then drag the range or type the exact start and end times.
- Switch episodes above the editor preview. Use **Источник** to choose another audio version or excerpt. Each episode has its own draft and playback position.
- For local files choose **Из папки**. FastClipper reads season and episode numbers from filenames such as `S02E03.mkv`. Choose an audio track in the editor when multiple tracks are available.

Availability depends on the source. FastClipper checks Collaps, then Turbo if needed. You can also use a local file or video link. The library does not store temporary stream URLs.

</details>

<details>
<summary><b>Local processing and manual tool setup</b></summary>

Video and speech processing run on your PC. To use your own trusted binaries, put `ffmpeg.exe`, `ffprobe.exe` and `ffplay.exe` beside `FastClipper.exe` or add their directory to `PATH`. Install `yt-dlp.exe` the same way for downloads.

</details>

<details>
<summary><b>Clips used in the demo</b></summary>

![Webcam and game framing in a lizok_ssk clip](img/editor-lizok.png)

The demo library uses three lizok_ssk clips, [А куда полетела?](https://www.tiktok.com/@funny.moment.twitch/video/7711346709351157014), [Очень смешно](https://www.tiktok.com/@funny.moment.twitch/video/7711521767113674006) and [Я взяла!](https://www.tiktok.com/@funny.moment.twitch/video/7711344589327633686). Titles, scores, timecodes and captions were set manually for the demo.

</details>

[Back to FastClipper](../README.en.md)
