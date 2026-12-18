# CS2 Highlights: guide for AI

Read this before touching the code. `README.md` is the front page for people; this is how the project works inside.

## What it is

A free, local Windows app that turns CS2 matches into videos. It reads the demo (`.dem`), chooses the best plays,
opens CS2 hidden, records, edits to the beat of the music and gives back the video, Shorts, thumbnails and texts for YouTube.
It also records clips while the person plays and shows the statistics of the account.

**Tauri 2** (Rust) with **React**, **Motion** and **Radix UI**.

## Rules that do not change

- The CS2 opened by the app always runs with `-insecure` and offline. Never connect to a server with HLAE or DemoTools2 loaded.
- With the game opened by the person, the app only films the window and reads Valve's Game State Integration. Never touch its process.
- Never write to the player's real configuration: the hidden CS2 uses a copy (`USRLOCALCSGO`).
- Passwords do not go through the app: each sign-in happens on the page of the service itself.
- The NCS terms forbid automatic downloads: the person is the one who clicks download.
- Never download or install an update without the person accepting it.
- No personal data in the repository: SteamID, demo names, player nicks, user paths. The tests read those from `.env`.
- Only two Markdowns in the project: `README.md` and this one.
- Everything in the repository is in English: code, comments, docs, commit messages. Portuguese exists only as the second text of `tr`/`t!` (below).

## Languages

The app speaks English and Portuguese (`language` in the settings: `auto`, `en` or `pt`; `auto` follows Windows, and English stands for any other language).
Both texts are written side by side, where they are used, so none can be missing:

- Interface (`i18n.ts`): `tr("Open folder", "Abrir pasta")`, also with template strings. Dates and numbers use `locale`.
- Engine (`lang.rs`): `tr!("Choose a match.", "Escolha uma partida.")` for a fixed text, `t!("Music: {}.", "Música: {}.", name)` for one with values.
- The log (`app.log`) and the messages of the build are only in English. Titles and descriptions for YouTube too.

Changing the language saves the settings and loads the page again; the interface asks the engine (`language`) before drawing anything.
Never compare a translated text: the name of a font (`FONTS`), a thumbnail style or a clip (`FACA`, `Clipe`) is an id, with its text elsewhere.

Some names on disk are still in Portuguese, because the data of who already uses the app has them: `meus_highlights.mp4`, `meu_pov`, `musicas`…
Do not rename them without bringing the old files along.

## Folders

```
src/            interface (React)
src-tauri/      engine (Rust), icons, sounds, fonts
  vendor/         Rust core of demoparser (MIT)
scripts/        build.ps1, installer.iss, make_icon.py, make_sounds.py
assets/         images of the README and variations of the icon
tools/          DemoTools2; HLAE is downloaded separately to tools/hlae
dist/           made by the build: portable app and installer (outside Git)
releases/       one folder per version, with what goes to GitHub Releases (outside Git)
```

```
src/                   interface
  main.tsx               window, navigation, state of the recording and the update notice
  Matches, Match, Run, Videos, SettingsPage    one screen per file
  Player.tsx             video player
  i18n.ts                the two languages
  ui.tsx                 controls; thumbs.ts draws the thumbnails on a canvas
src-tauri/src/         engine
  steam.rs   Steam, CS2 folders, replays and share code
  songs.rs   NCS music: panel with the site (ncs.css adapts it), downloaded file and credit
  matches.rs history of matches (Steam) and download of the demos
  demo.rs    reads the demo: kills, rounds, clutches
  plan.rs    kills/rounds + options -> clips to record
  cs2.rs     opens the hidden CS2 and drives the camera and the recording through the console (netcon)
  win.rs     processes on a hidden desktop
  skins.rs   skins: reads the files of CS2 (pak01) and writes DemoTools2.cfg
  post.rs    FFmpeg: intro, slow motion, music, text, transitions, volume, final video and Short
  card.rs    text of the clutch ("1x3"): lands with impact and sends out waves of its outline, frame by frame, in a transparent video
  cine.rs    camera of the intro: from in front of the victim to my eyes, as a HLAE campath
  music.rs   listens to the song (beats, sections, drops, hits) and decides the order, the cuts and the time of the clips
  downloads.rs  Download music tab: yt-dlp, one queue, MP3 or MP4
  tools.rs   dependencies: which programs the PC has and how to install the others
  pipeline.rs, library.rs, config.rs, lang.rs, lib.rs (commands of the interface)
src-tauri/vendor/      Rust core of demoparser (MIT)
```

Other modules: `clips.rs` and `live.rs` (clips during the game), `stats.rs`, `history.rs` and `rating.rs` (Stats tab), `accounts.rs` (sign-ins),
`discord.rs` and `presence.rs` (status), `update.rs` (update of the app), `audio.rs` (beats of the music).

## Data of who uses it

Everything is in `%APPDATA%\CS2HighlightGenerator`, created the first time the app opens. None of it goes to Git:

| File | Content |
|---|---|
| `settings.json` | Settings. A bad key goes back to its default without losing the others (`Settings::parse`). |
| `videos_salvos.json` | List of videos with title, description and tags. |
| `partidas_<steamid>.json`, `historico\`, `stats\` | History and numbers of the matches. |
| `musicas\`, `clips\`, `app.log` | Downloaded songs, clips still to be saved and the log. |
| `capas\` | A small frame of each Short and clip, for the lists. Never put a `<video>` in a list: it opens each whole file and freezes the app. |

`.env` is only for developers (`STEAMID` and `DEMO`, for the tests with real demos). The build creates it from `.env.example`.
The chosen skins go to `tools\demotools2\DemoTools2.cfg`, outside Git; the installer takes `DemoTools2.default.cfg`, which is clean.

## Commands

```powershell
npm install
npx tauri dev
cargo test --release --manifest-path src-tauri\Cargo.toml
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
```

- Close the app of `dist` before the build: it makes `dist\CS2 Highlights` again and, with Inno Setup 6, `dist\CS2Highlights-Setup.exe`.
- To test without touching your data, set `CS2HL_DATA` to an empty folder.
- The `real_cs2` test records real clips and measures whether CS2 takes the focus, shows up or makes a sound. It uses the `DEMO` of `.env`:
  `$env:OUT="C:\folder"; cargo test --release --manifest-path src-tauri\Cargo.toml real_cs2 -- --ignored --nocapture`

## How each part behaves

Canceling loses nothing: the finished clips are used next time. Making the same match again creates
`meus_highlights_2.mp4`, `_3`… without deleting the previous one.

Each match becomes a folder in `Videos\CS2 Highlights\<date>_<map>\`, with the final video, the separate clips
(`meu_pov\`, `pov_vitimas\`, `partida\`), `short.mp4`, `short_2.mp4`…, `thumbnails\` and `console.log`.

**Editing:** the unit is the round: a selected round goes in whole, and its parts stay together, with straight cuts between them. The video opens
with your name and the numbers on top until the first kill; there is no text on the clips. With music, the best round comes on the main drop (without
music, it opens the video). Until shortly before its first kill, a camera (`cine.rs`) stays in front
of the victim, close, for about 1 s, and flies along the line of the shot to my eyes, in the same take. It only goes in if the victim
walks forward and there is no smoke on the way nor a kill through a wall or smoke; otherwise, the intro is the usual one. The Short starts already in my eyes. The last kill of a 4K, ACE or clutch is in slow motion.
A won clutch is a single take, without the victims' view in that round (it splits only if 12 s pass between two kills): when it becomes
1 against N (up to 6 s before the first kill), the game darkens in slow motion for 1.7 s, with "1xN" and a deep impact on top.
The text always shows: if the clip starts after that (the camera of the intro), it comes in with the clip; in the first clip of the video, right after the title.
A single kill takes up to 4 s. Each victim's view lasts 1.4 s (1 to 1.5 s with music), only in multikills and clutches. The number of kills
(title, intro, thumbnail) is the one of the whole match; only the Short of one round has the name of the play. **Order** (`order`): `auto` puts the best round on the main drop, the second at the end, and lets the music choose the
place of the others; `match` follows the match; `best_last` opens with the second and ends with the best.

**Impact rounds:** each round gets a score: how many kills and how fast, clutch, how much they changed the chance of
winning the round, health, weapons of both sides, score and whether the round was won. The highest one (the star in the match) goes to the main drop and becomes the Short and the background of the thumbnail. "Impact rounds only" leaves in the video just the ones that stand out in that match.

**Sync with the music** (`music.rs`): works for any song and happens **before** recording, so CS2 records only the part the music asks for.
1. Listen: spectrum every 10 ms in 40 bands, hits (SuperFlux), tempo by autocorrelation, beats by dynamic programming (Ellis),
   bars and sections by Foote's novelty. A drop is the volume or the bass coming back at once after 2 bars, 1 or half without it.
   Below 100 BPM the kick decides which beats count; otherwise they fall on the snare.
2. Arrange (`arrange`): the song plays once, from the start, without skipping or repeating (a part that comes back sounds like a loop). For each clip, from
   which beat to which it can go, with each kill on a hit. The best path comes from dynamic programming: energy at the kills, cuts at the start
   of a bar, the first kill of the best round on the main drop (the first of the strongest, not the entry of the beat) and the end at a change of
   part, where the music fades. The time between two kills speeds up or stretches by up to 15%, never the shots. The Short can start at any point.
3. Order (`order`): starts with rounds that fill the introduction up to the drop and tries swapping places. If the plays do not fit the song, the
   weakest rounds leave.

The volume steps back right before each kill, rises with it and returns to normal, with a slight zoom. The name of the clip has the recorded ticks:
with another song, it is used again if it covers the new part. To check with real songs: the `real_songs` test (`SONGS=<folder>`).

**Enemy's camera:** has half the saturation of the rest of the video and no text.

**Download music** (`downloads.rs`): the address has to be an http(s) page, never an option of yt-dlp nor a file of the PC. MP3 from 128 to 320 kbps or
MP4 at the chosen height; between videos of the same size, it prefers H.264 with AAC, which opens anywhere. The folder is `download_dir`
(`Music\CS2 Highlights`). A finished MP3 becomes the music of the video with **Use in the video**. On YouTube, yt-dlp needs Deno.

**Dependencies** (Settings, `tools.rs`): looks for FFmpeg, HLAE, DemoTools2, yt-dlp and Deno. **Install all** downloads the missing ones from the last
release of each project on GitHub, checks the published SHA-256 and puts them in `%APPDATA%\CS2HighlightGenerator\tools`. With nothing missing, the same
button updates yt-dlp. It downloads only when the person clicks.
DemoTools2 comes with the app, and it is how `base()` finds the app's folder.

**Favorites:** the star of a downloaded match keeps the file name of the demo in `favorites` (`settings.json`).

**NCS music** (inside the match) shows the lists of NCS in a panel of the app. You listen and click **Use**; the song goes
into the video and the credit NCS asks for goes to the description by itself. The files are in
`%APPDATA%\CS2HighlightGenerator\musicas`. The NCS terms do not let a program download by itself.
Without an account, NCS allows 3 songs a day; with **Sign in to NCS**, 20. The sign-in stays in the app.

**Picture:** CS2 records in 4:3 as tall as the video (1920x1440 for 1440p) and the video is stretched to 16:9, with 150% saturation. Both are in the settings.
The hidden CS2 always uses the best graphics (`recording_config`), whatever the person plays with.

**Effects:** motion blur (CS2 gives 8 frames for each one, 3 are mixed), blurred background (`r_dof_override`) and sky (`mirv_sky`, skies of CS2 itself) are in the
recording, so they are part of the name of the clip (`plan::take`). Color filter (`post::filter`) and rain or snow (`weather.rs`, added over the picture) come in the editing: no new recording.

**Skins:** the Skins tab shows the knives, gloves, weapons and agents with the names and images of the installed CS2. The choices go
to `tools\demotools2\DemoTools2.cfg` when the recording starts. Changing a skin makes the old clips be recorded again.
A weapon picked up from another player keeps that player's skin.

**Clips:** the Clips tab records your multikills while you play, only in Competitive and Premier. FFmpeg films the CS2 window
with the encoder of the graphics card, and the last seconds stay in memory (or on the SSD), already compressed. The files are
written when the match ends, the game closes or the waiting clips pass 1 GB. The shortcut (F8) saves any play. A sound tells when a clip is kept
(four options in the settings, made by `scripts/make_sounds.py`). The kills
come from Game State Integration, Valve's official feature: the app only writes `gamestate_integration_cs2highlights.cfg` in the
game's `cfg` folder and does not touch its process. After turning it on, reopen CS2 once. Closing the window
leaves the app by the clock (to end it, use **Quit** on its icon) or ends it, as set in **Settings > Application**.
When the folder of the clips changes, the app asks whether the ones already saved come along (`relocate`); to another disk, each original leaves only after its copy is whole.

**Stats:** a single page, with filters of mode, map and period, over all the Premier and Competitive matches of the account. They come from CS2's personal data page on
Steam, read in a window of the app after you sign in on it (`history.rs` and `history.js`), and are kept in `partidas_<steamid>.json`. The weapons table uses the numbers Steam keeps of the account since CS:GO (`Steam\appcache\stats`).
The other views come from the downloaded demos, counted on the PC itself and checked against Valve's
score. The result of each match is in `%APPDATA%\CS2HighlightGenerator\stats` and stays valid after the demo is deleted.
Rating 3.0 (`rating.rs`) follows what HLTV explains, with the weights measured by the [cs2-stats](https://github.com/SamGu-NRX/cs2-stats) project (GPL-3.0). Without a demo, it is estimated from the score.

**Compilation of several matches:** in Matches > Downloaded, **Select several** joins the best plays in a single video. Inside, the
matches become one (`demo::join`: rounds and ticks of each one shifted). The clips stay in the folder of their match and serve any video.

**Discord status:** shows menu, lobby, mode, map (and whether it is from the Workshop), score, kills, deaths and assists, live. The GSI gives the match, at once.
The lobby, and whether the match is Premier or Competitive, come from the public card of the Steam profile (`presence.rs`), read every 15 s only with CS2 open and the status on.
It needs public game details; without them, only what the GSI says shows up. How many are in the lobby and whether a match is being searched for, neither of them tells:
Steam does not give an account's own status to another program (`GetFriendRichPresence` comes back empty). The name and image come from the
"Clipping with CS2" application (`ID` in `discord.rs`), edited at discord.com/developers/applications.

**Update** (`update.rs`): when the app opens, it looks for a higher version in the project's GitHub Releases and a notice comes down from the top. It never downloads or installs before the person clicks **Update**
(the button in Settings > Application brings the same notice). Then it downloads `CS2Highlights-Setup.exe`, checks the SHA-256 and
installs over the folder it runs from, once there is no recording, no download and CS2 is closed. The project is the `origin` of Git
at the time of the build (`build.rs`); without `origin`, the app does not look.
To publish: raise `version` in `src-tauri\Cargo.toml` (the only one that counts), run the build and create a release with the tag `v<version>`, the installer
from `releases\v<version>` and the text of `notes.txt`. Do not change the name of the installer.

**Accounts:** Settings > Accounts signs in to Steam, NCS and YouTube on the page of each one (`accounts.rs`); the session stays only in the WebView2 of this PC.

**Theme:** light, dark or as Windows (`theme`). Every color is a `light-dark()`, and `color-scheme` is in charge: the sidebar and the player are always
dark. The `target` of Vite has to be `chrome123` or newer; below that the colors are rewritten and those two areas get dark text, only in the built app.

**Videos:** Videos and Shorts sub-tabs. Deleting, one or several, sends them to the Recycle Bin and leaves the separate clips. **Make Shorts** (`more_shorts`) uses the clips already
recorded and the music of the video, without opening CS2. It needs the demo: the `.json` beside the video tells which one; in older ones, the date and map of the folder.
The description is the name of the song, with the credit NCS asks for, and the hashtags.

**Fonts in the title:** select a part and choose it in **Font**. They are Unicode letters: they stay the same when pasted on YouTube, and
each one counts as 2 of the 100 characters.

**Thumbnails:** "Speed", "Classic" and "Call" use two pictures taken in CS2 (with and without the weapon, in `thumbnails\scenes`) to cut out the weapon.
"Hero", "Clean", "Studio", "Poster" and "Label" use your player seen from in front: a still HLAE camera (`portrait` in `cs2.rs`)
photographs them at the shot, without particles, together with `playersMatte`, which cuts them out (`_eu.png` and `_eu_m.png`).
In a compilation of different maps seven more come in, with 2 or 3 maps mixed (`blend` in `thumbs.ts`) and the kills above the number of matches.
The pictures come from the folder of each match (`places` in `pipeline.rs`), and the recording takes at least one per match. With more than 2 matches, the person chooses the maps on the video's screen.
"One player per map" needs the picture of the player in all the chosen ones; "Player in the number", a total of two digits.
The styles follow the CS2 highlights channels. The colors can be changed in any video. The round of the background, only while the app is not closed
after the recording.

## Inside

### History of matches

Valve's match service only answers who is "playing" CS2. A short copy of the app (`--matches`) presents itself that way
through the `steam_api64.dll` of the installed game, asks for the list and leaves: it takes about 5 s, and during that time Steam shows you in the game.
It needs Steam open and CS2 closed. Valve gives the last 8 and keeps each demo for about 30 days; the ones the app has seen
are in `%APPDATA%\CS2HighlightGenerator\historico`.

### How CS2 records in the background

With `fullscreen_min_on_focus_loss 1` in the player's configuration, CS2 minimizes itself when it loses the focus (even with
`-windowed`) and the recording gets ~8 times slower. So:
- CS2 uses a **copy** of the player's configuration (`USRLOCALCSGO`), with a borderless window that never minimizes;
  the original files are not touched;
- it runs on another Windows desktop (`CreateDesktopW`), where neither the game nor the DemoTools2 menu shows up;
- it is tied to the app by a Job Object: if the app closes, the hidden CS2 closes with it.

### Verified behavior of CS2

| Item | Result |
|---|---|
| Name of the demo | `match730_<outcomeid:021>_<…>_<…>.dem`; the share code is matched by the outcomeid. |
| Signed-in account | `ActiveUser` in the registry keeps the old value after Steam closes; it only counts if `pid` is the one of the open Steam. |
| Seek before "Host activate: Playing Demo" | **Crashes CS2**; the app waits for that line. |
| `spec_player_by_accountid` | Does not exist. The app uses `spec_player <slot+1>` and confirms by "TrueView active for slot N". |
| Demo from before the last CS2 update | The console says "TrueView is DISABLED" and does not confirm the camera; it is right anyway, and the app does not wait. |
| HUD in a demo | CS2 shows the spectator one. `dt2_pov 1` changes to the player's, but locks on who is on camera: it turns on after `spec_player` and off before each seek. |
| End of the match | The victory screen opens at the tick of the last kill: the app hides it (`mirv_panorama panelStyle panelId=EndOfMatch`). About 0.5 s later the camera goes to the winners; the app stops before that and holds the frame for 0.75 s. After that the camera does not come back even with a seek, so CS2 is reopened if a clip is still missing. |
| Seek with the player blind | The flash becomes a pink checkerboard; the app starts playing the demo before it. |
| Saved cvars (`r_show_build_info`…) | CS2 sends part of them to the Steam cloud; the session restores the original values before closing. |

**Any CS2 update can break HLAE until a new version comes out.** In that case, download the new HLAE and set its folder in the
settings, or change the method to "Script for OBS".
