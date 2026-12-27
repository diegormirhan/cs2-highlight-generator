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

<table>
  <tr>
    <td width="50%"><img src="assets/readme/plays.webp" alt="Chooses the best plays"></td>
    <td width="50%"><img src="assets/readme/recording.webp" alt="Records without getting in the way"></td>
  </tr>
  <tr>
    <td valign="top"><strong>Chooses the best plays</strong><br>Each round is scored by its kills, clutch, health, weapons and moment of the match. You pick what goes in.</td>
    <td valign="top"><strong>Records without getting in the way</strong><br>CS2 runs hidden: it does not show on the screen, take the focus or make a sound.</td>
  </tr>
</table>

<table>
  <tr>
    <td width="50%"><img src="assets/readme/thumbnails.webp" alt="Draws the thumbnails"></td>
    <td width="50%"><img src="assets/readme/shorts.webp" alt="Makes the Shorts"></td>
  </tr>
  <tr>
    <td valign="top"><strong>Draws the thumbnails</strong><br>More than 15 styles, with your player and your weapon, in the color you like. The title, description and tags come written.</td>
    <td valign="top"><strong>Makes the Shorts</strong><br>Vertical videos of the rounds you choose, with thumbnails in 9:16. <strong>Post</strong> publishes on YouTube and opens Instagram or TikTok.</td>
  </tr>
</table>

<table>
  <tr>
    <td width="50%"><img src="assets/readme/clips.webp" alt="Records while you play"></td>
    <td width="50%"><img src="assets/readme/replay.webp" alt="Keeps the last minutes"></td>
  </tr>
  <tr>
    <td valign="top"><strong>Records while you play</strong><br>Multikills become clips by themselves in Competitive and Premier. F8 saves any play, and the list is separated by day.</td>
    <td valign="top"><strong>Keeps the last minutes</strong><br>Replay Buffer films the window of Discord, or of another app. F9 saves what just happened, with your voice if you want.</td>
  </tr>
</table>

<table>
  <tr>
    <td width="50%"><img src="assets/readme/stats.webp" alt="Shows your progress"></td>
    <td width="50%"><img src="assets/readme/skins.webp" alt="Changes the skins of the video"></td>
  </tr>
  <tr>
    <td valign="top"><strong>Shows your progress</strong><br>Rating 3.0, K/D, maps, times of day and weapons, with the whole history of your account.</td>
    <td valign="top"><strong>Changes the skins of the video</strong><br>Knives, gloves, weapons and agents, only in the video. Nothing changes in your account.</td>
  </tr>
</table>

<table>
  <tr>
    <td width="50%"><img src="assets/readme/music.webp" alt="Finds the music"></td>
    <td width="50%"><img src="assets/readme/optimize.webp" alt="Prepares the PC"></td>
  </tr>
  <tr>
    <td valign="top"><strong>Finds the music</strong><br>Listen on YouTube Music or NCS and use the song with one click, or paste a link to get it in MP3 or MP4.</td>
    <td valign="top"><strong>Prepares the PC</strong><br>Shows how busy the PC is and what holds your FPS, and frees memory and disk. It never touches CS2.</td>
  </tr>
</table>

<table>
  <tr>
    <td width="50%"><img src="assets/readme/publish.webp" alt="Publishes on YouTube"></td>
    <td width="50%"><img src="assets/readme/glass.webp" alt="Looks like glass"></td>
  </tr>
  <tr>
    <td valign="top"><strong>Publishes on YouTube</strong><br>Check the thumbnail, the texts and who can watch, and the app sends the video. If the internet drops, it goes on from where it was.</td>
    <td valign="top"><strong>Looks like glass</strong><br>With Liquid Glass, the app lets you see what is behind it. There are also light and dark themes, eight colors and zoom from 80% to 150%.</td>
  </tr>
</table>

And also:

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
2. Select the rounds, choose the music and click **Make the video**.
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
