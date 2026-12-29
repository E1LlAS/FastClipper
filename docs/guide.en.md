# FastClipper 1.1.1.3 for Windows

[Home](../README.en.md) · [Speech models](speech.en.md) · [Русский](guide.md)

## Make your first clip

1. Download [FastClipper.exe](https://github.com/E1LlAS/FastClipper/releases/latest/download/FastClipper.exe), launch it, choose **English** and pick a folder for your videos. You can skip the streamer name. Click **Get started**.
2. On the **New clip** screen, click **Open file** and choose a video. If your library already has clips, go to **Video → Videos and files → Choose file**.
3. Choose **Full recording → Open in editor**. Set the start and end points. To remove part of the middle, hover over **Cut section** to preview the range on the timeline, then click. Use **Restore cut** to bring it back.
4. Click **Export MP4**. The arrow beside it changes the file format. You can edit another clip during export. Open **Queue** at the top and click **Show in folder** on the completed job.

To change languages later, go to **Settings → Appearance → Interface language**.

If Windows reports a missing `MSVCP140.dll` or `VCRUNTIME140.dll`, install the [Microsoft Visual C++ v14 x64 runtime](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist?view=msvc-170). Select **Download video tools** during setup or under **Settings → App**. If you opened a file before installing FFmpeg, click **Download FFmpeg** in that dialog, then select **Retry import** or **Open in editor**.

## Where to start with a link

| Source | First step |
| --- | --- |
| YouTube or another supported video site | Paste the link in **Video → Videos and files** and click **Analyze video**. For YouTube, you can also enter a title and click **Find on YouTube**. |
| Past Twitch or Kick stream | Open **Recordings**, choose a stream, then select **Highlights → Find highlights**. |
| Existing Twitch or Kick clip | Choose **Twitch or Kick clip URL** on the **New clip** screen. |
| Live channel | Choose **Monitor stream** on the **New clip** screen. Set up chat, audio and voice triggers in **Settings → Live**. |

## Resume an edit

Open **In progress** under **Clips** or **Video** to find drafts with separate tracks. **History** lists the videos you’ve opened in the editor.

Double-clicking a clip in **Ready** opens the exported file as a single video. To edit the individual tracks, right-click the clip and choose **Resume project** if the project is available. If you see **Edited since last export**, export again to include your latest changes.

**Adjust boundaries** makes a new copy from the original recording without applying edits. It keeps both the first clip and its draft.

## Capture a live stream

Add a Twitch, Kick or YouTube channel. In **Settings → Live**, choose which signals to use and how much video to keep on each side of the event.

- **Chat and audio** work independently. If you get clips of gunfire without a reaction, reduce the weight of loudness. For recordings with a separate microphone track, select it for analysis.
- **YAMNet** can help distinguish game sounds from speech. Install the 7.5 MB model under **AI models**, enable loudness and turn on YAMNet under **Highlight signals and scoring**. It can still mistake a game character for the streamer.
- **Voice commands** listen to the entire stream, including guests. Enable **Save live clips by voice** in the live clip settings, then try “Клип!” Repeated commands within 20 seconds produce one clip. The command detector listens for Russian phrases. Twitch clips are limited to one minute.

## Find highlights in a recording

Click a peak on the heatmap to preview the moment. To rank candidates before saving them, enable **Rank with Qwen before saving**. If the panel offers setup instead, follow it to install Qwen.

- Turn on **Keep the whole sentence and reaction** to include the full sentence and reaction. Speech recognition can extend both edges by up to eight seconds each. Qwen can also use nearby lines for context.
- To resume an interrupted analysis, open the same recording and click **Resume analysis**. FastClipper reuses the completed sections and processes the incomplete section again.
- In **Clips**, open **All streams** to pick a stream or group results by stream when multiple sources are available. **All versions** shows other versions of the same moment. Your originals stay in the library.

## Change the framing between scenes

1. Open **Frames** and choose **9:16**. Try **Webcam + game** for the opening.
2. Move the playhead to the start of a reaction and click **New scene**. Choose **Face close-up** for a close-up or select a region manually. The output aspect ratio stays the same throughout the clip.
3. Choose TikTok, Shorts or Reels under **View → Safe zones**. Check that faces and captions clear the platform controls. Turn off **Platform controls** to leave only the outline. These guides disappear on export.
4. Choose **Two files · 9:16 and 16:9** to queue two exports. If the second format has no custom layout, it keeps the full source frame. Preview both versions if you use blur.

## Insert another video on the same track

Open **Editing**, move the playhead to the insertion point and choose **Insert video**. The rest of the track moves to the right. To cut without adding video, use **Split**.

Drag the edges to trim the new section. You can also move it to the beginning or end, duplicate it or undo the change. Click **Apply**. If you previously separated the voice from the background audio, run separation again on the new track. **Ctrl+Z** restores the previous track.

## Add captions

Under **Captions**, choose TinyASR or Whisper. Click **?** next to the model names for a [timing and error comparison](speech.en.md). TinyASR is bundled. Click the grey **Whisper** button, then **Download** next to **Speech in noisy recordings**. A new installation includes the speech module and model.

**Bleep profanity** replaces sound in the selected intervals. To mask the corresponding text as well, enable **Hide words in captions**. Check the timing against the preview.

<details>
<summary><b>Save a replay from OBS Studio</b></summary>

1. Run OBS Studio 28 or later on the same PC. Under **Tools → WebSocket Server Settings**, enable the server and check the port and password.
2. Under **Settings → Output**, enable Replay Buffer and choose a duration, for example 60 seconds. Apply the changes.
3. In FastClipper, open **Settings → OBS Studio**, enter the port and password, and connect. Click **Start buffer** if needed.
4. After the moment you want to keep, click **OBS · Save 60 s**. Open the clip from the notification or the Clips tab. A buffer that has been running for 20 seconds can only save those 20 seconds.

You can save a replay without going live. Configure automatic replays, the shortcut and the toolbar button separately under **Settings → OBS Studio**.

</details>

<details>
<summary><b>Work with movies, episodes and local folders</b></summary>

Open **Video → Movies and shows**. Enter the original or Russian title, or paste a Kinopoisk or IMDb link. Choose the title, season, episode and audio.

- **Edit** loads the video onto your computer. For a short scene choose **Excerpt**, then drag the range or type the exact start and end times.
- Switch episodes above the editor preview. Use **Source** to choose another audio version or excerpt. Each episode has its own draft and playback position.
- For local files choose **From folder**. FastClipper reads season and episode numbers from filenames such as `S02E03.mkv`. Choose an audio track in the editor when multiple tracks are available.

Availability depends on the source. FastClipper checks Collaps, then Turbo if needed. You can also use a local file or video link. The library does not store temporary stream URLs.

</details>

<details>
<summary><b>Local processing and manual tool setup</b></summary>

Video and speech processing run on your PC. **Download video tools** installs FFmpeg, FFprobe, FFplay and yt-dlp in the FastClipper profile (up to 144 MB). **All 6 tools** adds Whisper CLI and Real-ESRGAN (up to 198 MB total). The Whisper speech model is optional and separate.

Under **Settings → AI models**, find a task on the left and its model on the right. **Semantic search** downloads BGE-M3 with a local Ollama runtime that starts when needed. **2× video upscaling** downloads and extracts Real-ESRGAN. Upscaling requires a GPU with Vulkan support.

To use your own trusted binaries, put `ffmpeg.exe`, `ffprobe.exe` and `ffplay.exe` beside `FastClipper.exe` or add their directory to `PATH`. Install `yt-dlp.exe` the same way for downloads.

</details>

<details>
<summary><b>Clips used in the demo</b></summary>

![Webcam and game framing in a lizok_ssk clip](img/editor-lizok.png)

The demo library uses three lizok_ssk clips, [А куда полетела?](https://www.tiktok.com/@funny.moment.twitch/video/7711346709351157014), [Очень смешно](https://www.tiktok.com/@funny.moment.twitch/video/7711521767113674006) and [Я взяла!](https://www.tiktok.com/@funny.moment.twitch/video/7711344589327633686). Titles, scores, timecodes and captions were set manually for the demo.

</details>

[Back to FastClipper](../README.en.md)
