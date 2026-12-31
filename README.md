<div align="center">
  <img src="src/icon.svg" width="132" alt="CS2 Highlights logo">
  <h1>CS2 Highlights</h1>
  <p><strong>Turns your CS2 matches into videos and Shorts, ready to post.</strong><br>
  The app reads the demo, records the best plays with the game hidden and edits them to the beat of the music.</p>
  <p>
    <img src="https://img.shields.io/badge/Windows-10%20and%2011-e23a2e?style=flat-square" alt="Windows 10 and 11">
    <img src="https://img.shields.io/badge/Rust-Tauri%202-ff8a47?style=flat-square" alt="Rust and Tauri 2">
    <img src="https://img.shields.io/badge/React-19-ff8a47?style=flat-square" alt="React 19">
    <img src="https://img.shields.io/badge/license-GPL%20v3-555?style=flat-square" alt="GPL v3 license">
  </p>
  <p><a href="#what-it-does">What it does</a> · <a href="#install">Install</a> · <a href="#use">Use</a> · <a href="#build">Build</a> · <a href="#questions">Questions</a></p>
  <br>
  <img src="assets/readme/demo.webp" width="880" alt="The app in use: choosing the match, making the video, changing the thumbnail, making Shorts and seeing the statistics">
  <p><sub><a href="assets/readme/demo.mp4">Watch the video in high quality</a>. The matches and names are examples.</sub></p>
</div>

## What it does

Click any screenshot to open its walkthrough. The matches, names and statistics are examples.

### Choose the plays

Open a match and pick the kills to keep. Drag a round along the timeline to move it in the video.

[![Match review with the kill list and round timeline](assets/readme/plays.webp)](assets/readme/plays.mp4)

[Watch the video](assets/readme/plays.mp4)

### Preview an effect for each round

Click a round or press **Enter**. Hover over a camera or move with the arrow keys to preview it. Choose **Automatic** to let the app decide or **None** to skip the effect for that round.

[![Round menu showing a preview of the dive and the effects available for that play](assets/readme/effects.webp)](assets/readme/effects.mp4)

[Watch the video](assets/readme/effects.mp4)

### Record in the background

Click **Make the video**. The app opens the demo in a hidden CS2 window, records the clips and cuts them to the beat. Follow the progress from the recording screen.

[![Recording progress for a match](assets/readme/recording.webp)](assets/readme/recording.mp4)

[Watch the video](assets/readme/recording.mp4)

### Design a thumbnail

Pick a frame, try different layouts and change the accent color. The app draws the title over your player and weapon.

[![Thumbnail editor with the selected layout and color swatches](assets/readme/thumbnails.webp)](assets/readme/thumbnails.mp4)

[Watch the video](assets/readme/thumbnails.mp4)

### Make vertical Shorts

Select rounds from a finished video. Turn each one into a Short or join several in one vertical edit with a matching cover.

[![Vertical Short and its cover](assets/readme/shorts.webp)](assets/readme/shorts.mp4)

[Watch the video](assets/readme/shorts.mp4)

### Review a YouTube post

Check the title, description, thumbnail and visibility before you upload. The app can resume an interrupted upload.

[![YouTube review screen and visibility choices](assets/readme/publish.webp)](assets/readme/publish.mp4)

[Watch the video](assets/readme/publish.mp4)

### Save plays while you play

Automatic clips capture multikills in Competitive and Premier. Press **F8** to save a play yourself, then browse clips by day.

[![Clips grouped by recording date](assets/readme/clips.webp)](assets/readme/clips.mp4)

[Watch the video](assets/readme/clips.mp4)

### Save the last few minutes

Select an app window in Replay and choose how far back to keep. Press **F9** to save what just happened, optionally with your microphone.

[![Replay with a window selected and previously saved replays](assets/readme/replay.webp)](assets/readme/replay.mp4)

[Watch the video](assets/readme/replay.mp4)

### Record a window

In **Record**, choose an app window, start, and stop when you are done. The whole recording is saved, with the sound of the app and, if you want, your microphone.

### Track your progress

Compare rating, K/D and results across maps, weapons and times of day in your match history.

[![Player statistics and performance charts](assets/readme/stats.webp)](assets/readme/stats.mp4)

[Watch the video](assets/readme/stats.mp4)

### Change the look of a recording

Preview weapons, gloves, knives and agents for demo recordings. Your inventory stays the same.

[![Skin picker for a rifle](assets/readme/skins.webp)](assets/readme/skins.mp4)

[Watch the video](assets/readme/skins.mp4)

### Find a soundtrack

Search by link in **Download music** and follow the queue. You can also choose a song from the music panel when editing a match.

[![Music search results and download queue](assets/readme/music.webp)](assets/readme/music.mp4)

[Watch the video](assets/readme/music.mp4)

### Check performance

See CPU, GPU and memory usage before recording. Review the suggested actions and choose what to clean up.

[![Performance charts and optimization options](assets/readme/optimize.webp)](assets/readme/optimize.mp4)

[Watch the video](assets/readme/optimize.mp4)

### Personalize the app

Choose a light, dark or glass theme, pick an accent color and adjust the zoom.

[![Appearance settings with themes and accent colors](assets/readme/glass.webp)](assets/readme/glass.mp4)

[Watch the video](assets/readme/glass.mp4)

### More editing options

- **Synced music:** the best round lands on the drop, and the kills and cuts fall on the beat.
- **Cameras of a movie:** dives, orbits, the path of the bullet, the victim's view, split screen and more.
- **Rain and skies:** the rain of CS2 itself, with its sound, plus snow, sunset, storm and night skies, and color filters.
- **Kill feed that stays:** your kills remain on the screen until the round is over.
- **Compilation:** the best plays of several matches in a single video.
- **Your folders:** choose where the videos, songs and clips go, and the files you have move along.
- **Discord status:** map, score and kills, live.
- **English and Portuguese**, with the updates inside the app.

## Install

1. Download `CS2Highlights-Setup.exe` from the **Releases** page and open it.
2. If Windows says it does not know the app, click **More info**, then **Run anyway**. The app has no paid digital signature.

You need Windows 10 or 11, Steam open and CS2 installed. FFmpeg, HLAE and DemoTools2 are included. **Settings > Dependencies** finds and installs whatever is missing.

## Use

1. In **Matches**, choose a downloaded match or download one from the history.
2. Select the rounds, click a round to preview its effects, choose the music and click **Make the video**.
3. In **Videos**, choose the thumbnail, check the texts and click **Post**.

The videos are saved in `Videos\CS2 Highlights`.

## Build

You need [Rust](https://rustup.rs), [Node](https://nodejs.org), [FFmpeg](https://www.gyan.dev/ffmpeg/builds/) in the PATH and
[HLAE](https://github.com/advancedfx/advancedfx/releases) extracted to `tools\hlae`. To make the installer, also [Inno Setup 6](https://jrsoftware.org/isinfo.php).

```powershell
npm install
npx tauri dev
```

To make the program:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
```

The build creates the `dist` folder with the app, ready to open, and the installer.
The first build downloads [FFmpeg Essentials 8.1.2](https://github.com/GyanD/codexffmpeg/releases/tag/8.1.2),
checks the archive and executable against pinned SHA-256 hashes and caches the executable in the Cargo target folder.
To build offline or bundle a different edition, pass `-Ffmpeg C:\path\ffmpeg.exe` to the build script.

<details>
<summary><strong>How the project is organized</strong></summary>
<br>

| Folder | What it has |
|---|---|
| `src` | The interface, in React |
| `src-tauri` | The engine, in Rust |
| `scripts` | Build, installer and the makers of the icon and sounds |
| `tools` | DemoTools2 and, after you download it, HLAE |
| `assets` | Images of this page |
| `dist` | The finished app, made by the build |

Using AI on the project? [CLAUDE.md](CLAUDE.md) explains the whole code to it.

</details>

## Questions

<details>
<summary><strong>Can I get banned?</strong></summary>
<br>
To record demos, the app opens CS2 offline and with <code>-insecure</code>, away from the servers protected by VAC. While you play, it only films the window and uses Game State Integration, Valve's official feature. It does not read or change the game's process.
</details>

<details>
<summary><strong>How do I publish on YouTube from the app?</strong></summary>
<br>
YouTube asks for keys of your own, which are free:
<ol>
<li>In <a href="https://console.cloud.google.com">Google Cloud</a>, create a project and turn on the <strong>YouTube Data API v3</strong>.</li>
<li>In <strong>Google Auth Platform</strong>, add your account as a test user and create a client of the type <strong>Desktop app</strong>.</li>
<li>Put its Client ID and Client Secret in <strong>Settings > Publish on YouTube</strong>.</li>
<li>In a video, click <strong>Post > YouTube</strong> and sign in.</li>
</ol>
Without the keys, <strong>Post</strong> opens the site of YouTube, and you send the video there.
</details>

<details>
<summary><strong>Where is my data?</strong></summary>
<br>
On your PC, in <code>%APPDATA%\CS2HighlightGenerator</code>. The folder is created the first time the app opens. There is no server of ours and no telemetry. The app looks for its updates on GitHub and reads your matches and the Discord status from Steam. Your passwords never go through it: to publish on YouTube you sign in on Google's page, and the app keeps only a key, encrypted by Windows.
</details>

<details>
<summary><strong>CS2 was updated and recording stopped working. What now?</strong></summary>
<br>
An update of the game can break HLAE until a new version comes out. Download the new HLAE and set its folder in <strong>Settings</strong>.
</details>

## License

The code is [GPL v3](LICENSE). The licenses of what it uses are in [CREDITS.txt](CREDITS.txt).
The images of the game belong to Valve. This project is not affiliated with Valve, HLTV, YouTube, Instagram, TikTok, Spotify, Discord or NCS.
