# FastClipper 1.1.3 for Windows

[Home](../README.en.md) · [Speech models](speech.en.md) · [Русский](guide.md)

## Make your first clip

1. Launch **FastClipper.exe** and choose **English**. Click **Get started** if everything is ready or **Download and start** if tools are missing. The button shows the download size (up to 144 MB).<br>
   To skip setup, choose **Continue without downloading**. You can install the tools later under **Settings → App → Download video tools**.
2. On the **New clip** screen, click **Open file** and choose a video. If your library already has clips, go to **Video → Videos and files → Choose file**.
3. Choose **Full recording → Open in editor**. Move the playhead to the first frame and click **Set start**. Move it to the end of the clip and click **Set end**. To remove part of the middle, hover over **Cut section** to preview the range on the timeline, then click. Use **Restore cut** to bring it back.
4. Click **Export MP4**. Choose a format and quality, then check the estimated size and folder. **Edit** changes the folder for this export only. Open **More options** to set the resolution or save two versions. Confirm the export. When the video is ready, open **Queue** and click **Show in folder**.

To change languages later, go to **Settings → Appearance → Interface language**.

If Windows reports a missing `MSVCP140.dll` or `VCRUNTIME140.dll`, install the [Microsoft Visual C++ v14 x64 runtime](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist?view=msvc-170). To install video tools later, go to **Settings → App → Download video tools**.

## Where to start with a link

Paste a link on the **New clip** screen or under **Clips** or **Recordings**. If the field is hidden, click **From URL** or press Ctrl+V while no other text field has focus. Check the action and confirm with the button or Enter.

| Source | Action |
| --- | --- |
| Twitch or Kick clip | **Download clip** adds it to **Originals**. |
| Past Twitch or Kick stream | **Open recording** opens the analysis dialog. |
| Twitch, Kick or YouTube channel | **Add channel** opens the channel settings. Auto clips start once you confirm. |
| YouTube or another supported video site | **Open video** starts processing the link. To search by title, go to **Video → Videos and files**. |

## How to save live highlights

On the **New clip** screen, choose **Live and auto clips**. Enter a username and pick a platform or paste a channel link. To watch and save clips manually, turn off **Auto clips** before clicking **Add**. Auto clips are on by default.

Under **Streamers**, use the switch next to a channel to turn auto clips on or off. **Waiting for stream** means setup is complete and the channel is offline. With auto clips off, FastClipper still checks whether the channel is live and shows its viewer count. Your existing clips stay in the library.

### Connect Twitch

You can watch streams and save clips to your PC without signing in.

To create clips on Twitch, open **Settings → Live → Sign in with Twitch**. Grant permission in your browser. Back in FastClipper, check your username and turn on **Create Twitch clips with my account**. This option starts off when you first sign in or switch accounts.

**Switch account** keeps your current account connected until you finish signing in. **Disconnect** removes it from this computer. Your saved clips stay in the library.

### Rewind a stream and save a clip without OBS

Click **Live** below a streamer’s name. Playback starts muted. Adjust the volume at the bottom. **Pin** keeps a mini player above the editor. Drag the title bar to move it.

In the expanded player, click **Chat** to read messages alongside the video. Rewind to see the reactions at that point. Click a message to jump to it. Scroll up to read older messages at your own pace, then click **Sync to video** to catch up.

| What to save | How to save it |
|---|---|
| The most recent footage | Click **Save last 30 s** on the channel card. Use the arrow beside it to switch between 30 and 60 seconds. |
| An earlier moment | Pause the player and drag the slider to the end of the moment. Use **‹ ›** to step through frames. The precise timestamp briefly appears beside the pause icon. The highlighted section shows what the clip will include. Click **Save**. |

**Back to live** returns to the latest frames. Playback has a short delay. FastClipper keeps about four minutes of recent footage. With auto clips off, it only buffers video while the player is open. If less footage is available, the button shows how much you can save.

Manual clips go to the library on your computer. You can open them in the editor straight away. OBS is still available for saving a local game or scene with a hotkey.

## How much is left to download?

The progress bar shows how much of a recording or its audio has downloaded and how much is left. Each counter switches to gigabytes at 1 GB. For example, “Downloaded 4.25 GB · 86 MB left”. The percentage covers this download. File checks, transcription and editing are separate steps.

The ≈ symbol marks an estimate based on available stream data. It can change during the download. If the total size is unknown, FastClipper shows the available measurements. Separate video and audio tracks count towards one download.

## Browse and select clips

Hover over the thumbnail of a local clip to start a muted preview. Adjust the volume at the bottom or click the speaker to mute it. Each new clip starts muted. In list view, move from the thumbnail into the preview window.

**Initial** marks a clip’s first score. After an AI review, the label changes to **AI score**. The label appears to the right of the number in list view and to the left on cards. Click the score to see both ratings. Older clips show only the information saved at the time.

Click **By score** to put the highest scores first. Click it again to restore the order in which you added the clips.

**To FastClipper desktop** adds a shortcut to **Desktop** inside the app. Click **Show in Explorer** or **Show in folder** to locate the video file on your PC.

To make room for more clips, collapse the streamer panel with the arrow beside its heading. Click **Streamers** to bring it back.

In a narrow window with no channels, click **Streamers** at the top to add your first channel. Use the grid and list icons to change views. Three dots in place of a thumbnail mean the frame is loading.

Click a clip to see its details or double-click to edit it. To select several clips, click the circles on their thumbnails or hold Ctrl while clicking clips. **Open in tabs** gives each clip its own editor tab. In a narrow window this button reads **Open**. **Combine into one video** joins the clips. **Template & export** applies common settings to the selection.

### Review a filtered list

When the list has at least two clips, select **Review** next to its heading. Press Right to keep a clip, Left to skip it, Space to pause or play and Backspace to undo the last decision.

If editing changed a clip’s length, hover over the duration with a pencil icon to compare the edit with the source.

If the original clip has saved messages, click **Chat** to read them during review. Click a message to jump to its frame. For clips with drafts, **Source** or **Before new edits** tells you which version is playing. With chat open, press Enter to keep reading at the same point in the editor. If the timeline already combines multiple segments, the editor keeps the saved playhead position. Go back to review to resume the same original clip at the frame you left. A paused video stays paused.

Right-click a source clip’s card or row. **Open chat** shows saved messages. If there are none, supported clips offer **Load chat**. It opens the editor and requests messages for the current time range.

Press Enter to edit the current clip. Select **Back to review** in the editor or **Resume review** in the library. The editor shows your clip number. While FastClipper is open, it keeps your choices and clip order even when editing moves a clip to Drafts.

Click **Resume later** or press Esc to pause. FastClipper keeps your place and choices until you quit the app. To finish early, keep at least one clip and click **Done**.

After the last clip, **Review results** reopens the summary. If you kept at least one clip, choose **Template & export** to review the edits or **Select in list** to select the clips in the library.

To start over, choose **Reset review** and confirm. Your clips and drafts stay on disk.

### Watch a batch edit before exporting

Select your clips, choose **Template & export**, pick a template and click **Prepare & review**. In **Review edits**, choose **Play** next to a prepared clip. Press Left or Right to switch clips. FastClipper makes a temporary HD preview with your edits, audio and captions. AI upscaling runs during export.

Playback starts muted. The volume control below the video only affects playback. Snow in the winter themes stays in the app.

## Queue multiple recordings

Open **Queue → Recordings → Add recording**. Paste a link and choose **Next**, or choose a local file. Select **Highlights** or **Split evenly**, adjust the settings and click **Queue**. Repeat to add another recording. Use the arrows to reorder waiting jobs.

**Pause after current** lets the active job finish. Adding another recording keeps the queue paused. If one recording fails, the others continue. You can minimize the window while the queue runs.

After restarting, check the list. **Resume queue** starts waiting jobs. For interrupted recordings, choose **Resume analysis** if a saved step is available. If you see **Start over**, check the clips already saved to avoid duplicates.

## Finish work in the background

On Windows, press **×** or **Alt+F4** during an export or recording analysis. FastClipper moves to the system tray, stops previews and reduces CPU use while the queue runs. Processing may take longer. Live recording settings stay the same.

- Click the tray icon or launch FastClipper again to restore the window, resume normal processing and cancel automatic exit.
- While recordings or exports are queued, right-click the icon and select **Queue** to check progress or stop a job. To stop auto clips for a live stream, use the channel card.
- FastClipper saves your work and exits when the queue finishes successfully. If something fails or needs confirmation, the window reopens.

Use **−** to minimize the window to the taskbar. When nothing is running, **×** closes the app.

## Read chat and add messages to a video

Open **Editor → Chat → From chat**. During playback, the latest message is highlighted. Pause to see later messages too. Scroll up to read at your own pace and click **Sync** or **Sync to video** to follow the video again. Search by name or text across the selected interval. Cutting out a scene hides its messages. Undo the cut to bring them back.

Click a timestamp to jump to the frame. Click a message or its checkbox to add it to the video. Click again to remove it. To write your own, move the playhead to the frame, choose **Custom message**, enter the name and text, then click **Add to video**. Use the pencil to edit your message. Nothing is sent to the streamer’s chat.

Select up to 12 messages per group. Choose **Classic**, **Bubble** or **Big**. Up to four messages can appear at once. **Chat times** preserves the gaps between messages. **Every 1.5 s** spaces the messages evenly. To show one at a time, choose **At once → 1**. Drag the group on the preview to reposition it or on the timeline to shift its timing.

When live chat is available, FastClipper saves up to 400 messages locally with the clip. Stream delay can affect timing. On supported Twitch and Kick clips, click **Load from archive** to look up the archive. [Lurkology](https://lurkology.com/) receives channel or video details and the requested time range only when you choose to load or refresh the archive. Some intervals may be missing. For long videos, move the playhead to the desired frame and refresh the list.

## Translate captions

1. Open **Captions** in the editor. Transcribe the audio, type your captions or drop a subtitle file into the editor. **Spoken language** sets the language of the recording.
2. Click **Translate…** and choose Russian, English or Ukrainian. Qwen translates the captions on your computer. If the model is missing, click **Set up Qwen**. You can leave clip scoring off.
3. Select **Translation only** or **Both languages** and click **Translate**. The bilingual layout puts the original above the translation. Each caption keeps its start and end times.

Use the menu next to **Translate…** to switch layouts or return to the original without translating again. To edit a line, select it and switch from the original to the target language above the text box. When you translate into the same language again, FastClipper only updates missing or changed lines. Check **Translate again** to refresh all machine translations. Your edits are kept where the source text is unchanged.

After editing the source, click **Untranslated** to jump to the first line that needs a new translation. The video will show the original text for those lines until you update them.

## Use a different caption color for each speaker

Select a caption and enable **Color by speaker** below its text. You can choose a speaker number manually without installing a model. For automatic detection, choose **Set up speaker detection**, install WeSpeaker, then return to the captions and choose **Detect speakers**. Check brief or overlapping lines by hand. Turning colors off keeps the speaker assignments.

If you close FastClipper during transcription or speaker detection, it waits for the result and saves a draft. To cancel transcription, select **Stop** in **Captions**.

## Resume an edit

**Continue editing** returns to the latest project with a draft. **Recent projects** lists up to five recent videos and links to the full history. In the editor, click the **Favorites** star to pin up to four tools. You can dismiss first-use tips with the close button.

Open **In progress** under **Clips** or **Video** to find drafts with separate tracks. **History** lists the videos you’ve opened in the editor.

Double-click a clip in **Ready** to open the exported video. To edit the individual tracks, right-click the clip and choose **Resume project** if the project is available. **Latest available export** shows the saved result. Export again to include new edits.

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

Under **Captions**, choose TinyASR or Whisper. Click **?** next to the model names for a [timing and error comparison](speech.en.md). TinyASR is bundled. Click **Whisper** with the download icon in Captions or live settings. Check the download size and disk space, then select **Download and install**. FastClipper includes the speech module if it is missing. Once installed, select **Whisper**. Cancelling leaves your current model selected.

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

Video and speech processing run on your PC. **Download video tools** installs FFmpeg, FFprobe, FFplay and yt-dlp in the FastClipper profile (up to 144 MB). **All 6 tools** adds Whisper CLI and Real-ESRGAN (up to 198 MB total). When all four video tools are present, choose **Add 2 more tools**. If only one of the extras is missing, the button shows its name. Once all six are present, select **Verify all 6 tools** to check them. Files that pass verification are kept. You can also choose individual tools. Install a Whisper speech model separately under **AI models**.

Under **Settings → AI models**, find a task on the left and its model on the right. **Semantic search** downloads BGE-M3 with a local Ollama runtime that starts when needed. **2× video upscaling** downloads and extracts Real-ESRGAN. Upscaling requires a GPU with Vulkan support.

To use your own trusted binaries, put `ffmpeg.exe`, `ffprobe.exe` and `ffplay.exe` beside `FastClipper.exe` or add their directory to `PATH`. Install `yt-dlp.exe` the same way for downloads.

</details>

<details>
<summary><b>Clips used in the demo</b></summary>

![Webcam and game framing in a lizok_ssk clip](img/editor-lizok.png)

The demo library uses three lizok_ssk clips, [А куда полетела?](https://www.tiktok.com/@funny.moment.twitch/video/7711346709351157014), [Очень смешно](https://www.tiktok.com/@funny.moment.twitch/video/7711521767113674006) and [Я взяла!](https://www.tiktok.com/@funny.moment.twitch/video/7711344589327633686). Titles, scores, timecodes and captions were set manually for the demo.

</details>

[Back to FastClipper](../README.en.md)
