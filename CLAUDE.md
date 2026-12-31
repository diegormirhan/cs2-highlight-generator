# CS2 Highlights: guide for AI

Read this before touching the code. `README.md` is the front page for people; this is how the project works inside.

## What it is

A free, local Windows app that turns CS2 matches into videos. It reads the demo (`.dem`), chooses the best plays,
opens CS2 hidden, records, edits to the beat of the music and gives back the video, Shorts, thumbnails and texts for YouTube.
It also records clips while the person plays, keeps the last minutes of the window of another app (Replay), records a window from start to stop (Record) and shows the statistics of the account.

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
Never compare a translated text nor use it as a class of CSS: the name of a font (`FONTS`), a thumbnail style or a clip (`FACA`, `Clipe`) is an id, with its text elsewhere.

Some names on disk are still in Portuguese, because the data of who already uses the app has them: `meus_highlights.mp4`, `meu_pov`…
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
  Publish.tsx            last look at a video before it goes to YouTube
  glass.ts               Liquid Glass: the lens of each pane that floats over the page
  i18n.ts                the two languages
  ui.tsx                 controls; thumbs.ts draws the thumbnails on a canvas
src-tauri/src/         engine
  steam.rs   Steam, CS2 folders, replays and share code
  songs.rs   YouTube Music and NCS: panel with the site (ncs.css adapts NCS), the chosen song and the credit
  matches.rs history of matches (Steam) and download of the demos
  demo.rs    reads the demo: kills, rounds, clutches
  plan.rs    kills/rounds + options -> clips to record
  cs2.rs     opens the hidden CS2 and drives the camera and the recording through the console (netcon)
  win.rs     processes on a hidden desktop
  skins.rs   skins: reads the files of CS2 (pak01) and writes DemoTools2.cfg
  post.rs    FFmpeg: intro, slow motion, music, text, transitions, volume, final video and Short
  card.rs    the words over the last kill, "2K" and "ACE": the serif of the opening, frame by frame, in a transparent video
  clutch.rs  the title "1x3" and its styles, which change the picture of the game itself
  cine.rs    camera path: from in front of the victim to my eyes, as a HLAE campath
  cams.rs    cameras of the other big effects (dive, travelling, dolly zoom, x-ray, orbit, bullet, other angle), only through space the demo or the map proves free
  walls.rs   the walls of a map, read from the installed CS2 (`world_physics` in its .vpk), and the way of the dive through what is empty
  glass.rs   what is behind the window, live and with little blur, for Liquid Glass
  extra.rs   a copy of a demo with something more for CS2 to show: its own rain, and my earlier kills in the kill feed
  effects.rs which rounds get a big effect, and what the last videos had
  music.rs   listens to the song (beats, sections, drops, hits) and decides the order, the cuts and the time of the clips
  downloads.rs  Download music tab: yt-dlp, one queue, MP3 or MP4
  folders.rs  takes the files along when a folder changes
  tools.rs   dependencies: which programs the PC has and how to install the others
  pipeline.rs, library.rs, config.rs, lang.rs, lib.rs (commands of the interface)
src-tauri/vendor/      Rust core of demoparser (MIT)
```

Other modules: `fps.rs` (what holds back the fps of CS2), `clips.rs` and `live.rs` (clips during the game), `replay.rs` (Replay tab), `record.rs` (Record tab), `stats.rs`, `history.rs` and `rating.rs` (Stats tab), `coach.rs` (match tips and the Analysis card in Stats), `report.rs` (page of a match), `accounts.rs` (sign-ins), `youtube.rs` (publishes on YouTube),
`discord.rs` and `presence.rs` (status), `optimize.rs` (Optimization tab), `update.rs` (update of the app), `audio.rs` (beats of the music).

## Data of who uses it

Everything is in `%APPDATA%\CS2HighlightGenerator`, created the first time the app opens. None of it goes to Git:

| File | Content |
|---|---|
| `settings.json` | Settings. A bad key goes back to its default without losing the others (`Settings::parse`). |
| `videos_salvos.json` | List of videos with title, description and tags. |
| `partidas_<steamid>.json`, `historico\`, `stats\`, `reports\`, `coach\` | History and numbers of the matches; `reports\` has the page of each one, as packed JSON, and `coach\` what the tips come from. |
| `efeitos_usados.json` | The effects of the last videos and Shorts, for the next one to differ. |
| `youtube_keys`, `youtube_account` | The keys of the person's project in Google Cloud and the sign-in that publishes on YouTube, encrypted by Windows for this user of this PC. |
| `clips\`, `app.log` | Clips still to be saved and the log. |
| `replay\` | The last minutes of the Replay tab. Emptied when the app opens and when the buffer is turned off. |
| `recording\` | What the Record tab films, until it is saved. Emptied when the app opens. |
| `capas\` | A small frame of each Short and clip, for the lists. Never put a `<video>` in a list: it opens each whole file and freezes the app. |

`.env` is only for developers (`STEAMID` and `DEMO`, for the tests with real demos, and `CLIENT_ID` and `SECRET_KEY`, for `real_google`). The build creates it from `.env.example`.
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
(`meu_pov\`, `pov_vitimas\`, `replay\`, `partida\`), `short.mp4`, `short_2.mp4`…, `thumbnails\` and `console.log`.

**Editing:** the unit is the round: a selected round goes in whole, and its parts stay together, with straight cuts between them. The video opens
with your name and the numbers on top until the first kill; there is no text on the clips. With music, the best round comes on the main drop (without
music, it opens the video). The last kill of a 4K, ACE or clutch is in slow motion.
A clutch counts as won only if I killed everybody who was left (`Round::finished`): with an enemy alive when the bomb explodes, it is a round like the others.
A won clutch stays together except for long gaps in Cuts mode. A manual choice can add the victims' views.
Up to 6 s before the first kill of the clutch, the game darkens in slow motion for 1.7 s. The title (`clutch.rs`) stays behind the weapon and has no sound of its own. Its styles move the picture of the game too, so
`post::Stretch` reads those frames of the clip alone, `clutch::play` changes them and the video takes them back in the same places. `clutch_style` selects one of eleven styles. Plasma has cyan, violet and amber variants. `auto` and unknown ids rotate through `STYLES` starting at `History::titles`.
Only `street` needs the camera and floor. `Studio::save` reads local demo ticks for that title and maps them to the time in the edit. `clutch/street.rs` uses a fixed view if the demo or map is missing, the player faces a very close wall, or a flying camera opens the clip.
The cut stays on the beat. `transitions::choose` considers how much time the surrounding kills leave, the motion and light of both scenes and the previous transition.
There are eight, and a switch turns them off (`crossfade` = 0): a straight cut, always the one inside a bar of the song; a real scope of the next scene that comes in large and settles; a turn of both views to the same side;
a flare of the lights of each scene; a wide lens that settles, only over the middle of the game, so its numbers and the canvas of a Short stay straight; the focus lost and found; a dissolve; and the place changing behind the weapon,
which needs the matte of the weapon at the end of the clip: today only clips recorded in the rain have it there.
The match page shows a preview of each before the video is made (`ClutchTitle.tsx`). A new style is a function from (picture, matte, seconds) to picture in `clutch.rs`, a line in its `STYLES` and its name and preview there.
The weapon is cut out with HLAE's `viewModelMatte`, recorded only in the slow moments (`gun_matte`, a `.wet` beside the clip); a clip without it has the text over the weapon.
Full Round keeps 1.5 s after a winning shot at round end, subject to the demo's final frames.
If the round goes on after I die, Full Round can switch once to a living teammate. Recording a whole match does this
only with `match_spectate_when_dead` on. `demo.rs` prefers one who survived
the round. Otherwise `outlives` takes the last to die, only if they lived more than 3 s longer than me.
`plan.rs` sets the switch at `goes_on` (22 ticks after death with the HUD, 2 s without it). With the HUD, `_mate`
keeps a clip with the switch separate from one recorded before this change.
A lone kill takes up to 4 s. A victim gets 2 s before the kill (up to 2.5 s with music) and 22 ticks after it to avoid a spectator switch.
The transition can hold the last frame. The closing fade starts 0.7 s after the final hit at the earliest. The number of kills
(title, intro, thumbnail) is the one of the whole match; only the Short of one round has the name of the play. **Order** (`order`): `auto` puts the best round on the main drop, the second at the end, and lets the music choose the
place of the others; `match` follows the match; `best_last` opens with the second and ends with the best.

**Big effects** (`effects.rs`): by default the app chooses them (`auto_effects`, `effects::fill`). It aims for at least 4 of each 5 rounds,
giving priority to 3 kills or more and clutches. It uses as many different kinds as the rounds take. Two adjacent rounds cannot
get the same one, but a round without an effect can separate two of a kind. Some lone kills have no suitable camera.
`real_cover` checks the target against how many rounds can take an effect in each local demo.
Turned off, each kind has its count: the victims' views (`death_screens`, 2), the camera path (`camera_paths`, 2) and the freeze frame (`freezes`, 0), each in as many
rounds as asked. One for each round at most, a round free between two of them, never the same kind twice in a row, spread over the video. What does not fit
is left out and the page of the match says so. In the camera path (`cine.rs`) a camera stays in front of the victim, close, for about 1 s, until shortly before the first kill,
and flies along the line of the shot to my eyes, in the same take. A round takes it only if the victim walks forward and there is no smoke on the way nor a kill
through a wall or smoke. The freeze frame stops the picture for 1.2 s at the last kill, with "3K", "4K" or "ACE" over it, instead of slow motion.
Nine more start at 0, under **More cameras** (`effects::Big`, in the order that settles a tie):
- before the first kill, ending in my eyes, each in the place of the camera path: `dives`, `travels`, `dollies`, `xrays`;
  The dive is one soft curve of 4 s (`walls::ways`): from the open sky, never through a roof, a wall or up again, by a door or a window when I am inside, slow to leave and to arrive.
  The way is a rod pulled straight in the empty space of the map, and the best one is the one that turns least. Slow and simple on purpose: fast or with many moves it looks like a robot.
  Rounds under the open sky come first (`cams::outdoors`); the ones under a roof only when those are not enough;
- one kill again, right after its round: `orbits` (only the last kill), `bullets` and `angles` in a free camera (`cams.rs`), and `enemy_replays`, as who died saw it, for a flick
  (25 degrees in 0.2 s) or a kill through a wall, never in a clutch. CS2 records as many times more frames as the replay is slowed (`Big::rate`), so none repeats;
- `splits`: at the last kill of a round with 2 or more, or a clutch, the victim's view takes half of the screen. It is a second clip with the same ticks as mine (`_lado`), without its sound.

`cine::free` tells whether a round suits a camera (not while I am flashed: the white screen covers it too); a kind that none suits is left out and named in the notice. `pick` adds one effect at a time while they fit: trying every
combination of 12 kinds would take forever. The name of a clip ends in its camera (`_cena`, `_dive`, `_orbit`…, `Big::tag`), so one is never taken for another. The replays are in `replay\`.
The script for OBS leaves the free cameras out.
Only for a camera chosen by hand, if the usual path does not fit, `cams::requested` tries a shorter one.
Except for the bullet, `compact` checks both sides along the whole shot and takes the one with more room at its tightest point.
It gives up if even that side has less than 40 units from the eyes (`BODY_ROOM`). This check does not change which effects the app picks.
Which kind comes first, where and the strength of each zoom change from the last three videos, without chance: the page shows what the video will have.
There the rounds can be dragged to another order, for that video only (`order` = `custom`).

**Small effects**, off at first: camera shake (AWP, Deagle, grenades) and the black bars of cinema while a camera flies into my eyes (`bars`, not in the Shorts). My kills stay in the kill feed until the round is over (`feed`, on at first: `mirv_deathmsg lifetimeMod`), through its cuts too: a clip that starts after some of them has them sent again (`extra.rs`) and `_feed` in its name.

**Shorts:** any round of the video, and never music: only the sound of the game and of the effects, so no song in the description. By default the best rounds are dealt to as many Shorts as asked (`shorts`),
each until it has a minute, up to 90 s. In **Choose…** the person says which rounds go and which ones share a Short (`short_rounds`, for that video only), with no limit of rounds nor of length. The game is 1500 pixels of the 1920-pixel frame, the kill feed goes across the top from the first kill, and the last one brings
"2K", "3K", "4K" or "ACE"; a lone kill has no text. CS2 records a little more of these rounds, as the cut for the song may be too short for the text. The rounds take turns between the camera path and the other cameras into my eyes that are on, recorded again for them if needed; with only one, the freeze frame comes in between.

**Impact rounds:** each round gets a score: how many kills and how fast, clutch, how much they changed the chance of
winning the round, health, weapons of both sides, score and whether the round was won. The highest one (the star in the match) goes to the main drop and becomes the background of the thumbnail. "Impact rounds only" leaves in the video just the ones that stand out in that match.

**Sync with the music** (`music.rs`): works for any song and happens **before** recording, so CS2 records only the part the music asks for.
1. Listen: spectrum every 10 ms in 40 bands, hits (SuperFlux), tempo by autocorrelation, beats by dynamic programming (Ellis),
   bars and sections by Foote's novelty. A drop is the volume or the bass coming back at once after 2 bars, 1 or half without it.
   Below 100 BPM the kick decides which beats count; otherwise they fall on the snare.
2. Arrange (`arrange`): the song plays once, from the start, without skipping or repeating (a part that comes back sounds like a loop). For each clip, from
   which beat to which it can go, with each kill on a hit. The best path comes from dynamic programming: energy at the kills, cuts at the start
   of a bar, the first kill of the best round on the main drop (the first of the strongest, not the entry of the beat) and the end at a change of
   part, where the music fades. The time between two kills speeds up or stretches by up to 15%, never the shots.
3. Order (`order`): starts with rounds that fill the introduction up to the drop and tries swapping places. If the plays do not fit the song, the
   weakest rounds leave.

The volume steps back right before each kill, rises with it and returns to normal, with a slight zoom. The name of the clip has the recorded ticks:
with another song, it is used again if it covers the new part. To check with real songs: the `real_songs` test (`SONGS=<folder>`).

**Enemy's camera:** has half the saturation of the rest of the video and no text.

**Download music** (`downloads.rs`): the address has to be an http(s) page, never an option of yt-dlp nor a file of the PC. MP3 from 128 to 320 kbps or
MP4 at the chosen height; between videos of the same size, it prefers H.264 with AAC, which opens anywhere. The folder is `download_dir`
(`Music\CS2 Highlights`). A finished MP3 becomes the music of the video with **Use in the video**. On YouTube, yt-dlp needs Deno.
A link of one song of Spotify works too: the app reads only the name, the artist and the length on its page, looks for them on YouTube by yt-dlp and takes the first of 5 videos with that length. Nothing is downloaded
from Spotify. Playlists and albums are refused on purpose: many downloads in a row make YouTube refuse yt-dlp.

**Dependencies** (Settings, `tools.rs`): looks for FFmpeg, HLAE, DemoTools2, yt-dlp and Deno. **Install all** downloads the missing ones from the last
release of each project on GitHub, checks the published SHA-256 and puts them in `%APPDATA%\CS2HighlightGenerator\tools`. With nothing missing, the same
button updates yt-dlp. It downloads only when the person clicks.
DemoTools2 comes with the app, and it is how `base()` finds the app's folder.

**Favorites:** the star of a downloaded match keeps the file name of the demo in `favorites` (`settings.json`).

**YouTube Music** (inside the match, `songs.rs`) opens the site in a panel of the app. You play a song and click **Use this song**: the app asks the site's player which one it is (`playing`),
and `downloads.rs` brings it by yt-dlp as an MP3 of 320 kbps, in the same queue and folder of the Download music tab. It works without an account; the one of Settings > Accounts is valid there.
The name of the file, `Artist - Song`, is the credit in the description. YouTube sometimes refuses yt-dlp for a while (`not a bot`): the app says so and does not try to get around it.
When testing, few downloads and no scripts over its pages: that is what makes it refuse.

**NCS** (same panel) shows the lists of NCS. You listen and click **Use**; the song goes into the video and the credit NCS asks for goes to the description by itself.
The files go to `download_dir`, with the other downloads, each with its credit in a `.txt` beside it (up to 2.6.0 they were in `musicas`, in the data folder: `songs::bring` moves them when the app opens). The NCS terms do not let a program download by itself: the button is the one of the site.
Without an account, NCS allows 3 songs a day; with **Sign in to NCS**, 20. The sign-in stays in the app.

**Picture:** CS2 records in 4:3 as tall as the video (1920x1440 for 1440p) and the video is stretched to 16:9, with 150% saturation. Both are in the settings.
The hidden CS2 always uses the best graphics (`recording_config`), whatever the person plays with.

**Effects:** motion blur (CS2 gives 8 frames for each one, 3 are mixed), blurred background (`r_dof_override`), sky (`mirv_sky`, skies of CS2 itself) and rain are in the
recording, so they are part of the name of the clip (`plan::take`). Color filter (`post::filter`) and snow (`weather.rs`, added over the picture) come in the editing: no new recording.
The rain is the one of CS2 (`rain_single_800`): `extra.rs` writes a copy of the demo, deleted after, where the server asks for its particles over the head of who is on camera and has them in the list of files to load. It stops at the roofs, and does not show up with motion blur, which stays off with it (`blurred`).
Its sound is the one of CS2 too (`heard`), read from the installed game and added in the editing, under the whole video: none of it is in the repository.
Most of the other rains of CS2 do not suit a sunny map: `rain` is almost invisible, and the splashes of `rain_storm` are black.

**Skins:** the Skins tab shows the knives, gloves, weapons and agents with the names and images of the installed CS2. The choices go
to `tools\demotools2\DemoTools2.cfg` when the recording starts. Changing a skin makes the old clips be recorded again.
A weapon picked up from another player keeps that player's skin.

**Clips:** the Clips tab records your multikills while you play, only in Competitive and Premier. FFmpeg films the CS2 window
with the encoder of the graphics card, and the last seconds stay in memory (or on the SSD), already compressed. `pick_encoder` first looks for an encoder that takes
the pictures straight from the card, without the trip to the memory: a third of the processor and half of the memory. Newer AMD cards refuse that in H.264 (error 18) unless FFmpeg makes the pictures readable by their shaders (`on_card`, `SHADER=1`).
If H.264 is refused anyway, it films in HEVC with 1.25 times the Mbps and the clip becomes H.264 when it is saved, with 1.5 times, to look the same. gfxcapture looks 3 times as often as the fps and one picture of each 3 is kept: asked for 60 it gives 52 to 57. Looking only twice as often did not give the game any fps.
The recorder runs at the normal priority: below it, a busy processor left 6 to 30 pictures of 175. If it stops by itself, the log has how busy the PC was, and what it had filmed still goes into the clips (`earlier`). The files are
written when the match ends, the game closes or the waiting clips pass 1 GB. The shortcut (F8) saves any play. A sound tells when a clip is kept
(four options in the settings, made by `scripts/make_sounds.py`). The kills
come from Game State Integration, Valve's official feature: the app only writes `gamestate_integration_cs2highlights.cfg` in the
game's `cfg` folder and does not touch its process. After turning it on, reopen CS2 once. Closing the window
leaves the app by the clock (to end it, use **Quit** on its icon) or ends it, as set in **Settings > Application**.

**Replay** (`replay.rs`): while on (off by default, and it stays as left), films the window of the chosen app, Discord at first, whenever it is open and
not minimized; never the screen. The picture is always 16:9, with the window in the middle (`clips::camera`; resized, it starts again to stay there). **Preview** films it apart, in small JPEGs, only while open. The recorder is the one of the clips (`Film` says what changes), with the
pieces on the disk, and always in H.264: a long replay would take minutes to convert. The sound goes apart, as 10 s files of PCM, because a window that stands still gives no pictures to FFmpeg, which would then hold the sound too;
the app's sound and the microphone are mixed only when saving. The button or the shortcut (F9) writes the last minutes filmed (1 to 120; the time without the
window does not count) to `Replays`, inside the videos folder. The name of the file has the app and the length, and it is how the app knows its own;
none is deleted by itself. Each shortcut is registered alone: never `unregister_all`.

**Record** (`record.rs`, `Record.tsx`): films the window of the chosen app from **Start recording** to **Stop and save**, with no limit of time, and writes it all to `Recordings`, inside the videos folder.
The filming (`Filming`), the takes, the file and the rows of the settings are the ones of Replay; it has its own app, options and pieces (`recording\`), so both can run at once.
With the window closed or minimized it waits, and that time is not in the video. The options are the ones of the start. The shortcut starts and stops; there is none at first (`shortcut`), as it is held all the time.
What could not be saved is kept (`failed`), to save again or discard. Quitting saves first and, if that fails, the app stays open; an update waits for the recording. A crash of the app or of the PC loses it.

**Match report** (`MatchReport.tsx`): `match_report` takes the path of the demo when it is ready, otherwise the date of the match.
The overview shows the score, duels, weapons and hits. A tip can open the round 3 s before the play.
**Rounds & replay** (`RoundReplay.tsx`) draws the players from above, from the positions in the report, without opening CS2.
The teams, events, bomb clock and chance of winning follow the same time as the map. Drag the timeline, play at 1×, 2× or 4×,
or click an event to play from 2 s before it.

**Stats:** a single page, with filters of mode, map and period, over all the Premier and Competitive matches of the account. They come from CS2's personal data page on
Steam, read in a window of the app after you sign in on it (`history.rs` and `history.js`), and are kept in `partidas_<steamid>.json`.
**Look for new matches** also asks Valve's match service (`matches.rs`), which has the last 8 before that page does, and the Premier rating; it needs CS2 closed. The two agree on the date to the second. The weapons table uses the numbers Steam keeps of the account since CS:GO (`Steam\appcache\stats`).
The other views come from the downloaded demos, counted on the PC itself and checked against Valve's
score. The result of each match is in `%APPDATA%\CS2HighlightGenerator\stats` and stays valid after the demo is deleted.
Rating 3.0 (`rating.rs`) follows what HLTV explains, with the weights measured by the [cs2-stats](https://github.com/SamGu-NRX/cs2-stats) project (GPL-3.0). Without a demo, it is estimated from the score.

**Page of a match** (`report.rs`, command `match_report`): the scoreboard of the ten, each round (economy, win chance, kills, where everybody walked), duels, weapons and grenades.
`demo::whole` reads the demo once for this page, the Stats tab and the rating, so counting a match for one of them (`stats::add`) keeps the others too. `reports\` has the result, with the version of the count in the name of the file:
the page still works after the demo is deleted, and a new version counts again only the demos that are here. The K, D, A and HS of the ten are the ones Valve shows, checked in 22 demos (`real_reports`); the ADR is up to 2 below,
as the events of the demo lose the fraction of each hit. A round given up in the freeze time was not played, and is not listed. A demo cut before its end (no names in it, or fewer rounds than Valve's score) is refused, and the report kept before stays.
A clutch is won only by killing everybody left, as in the video: one that the bomb won is a round like the others, here and in the Stats tab. Without a demo, the scoreboard comes from Valve's match service (no names) and Steam's page (names, no multikills);
what they do not say is `null`, never zero. The radar and its scale come from the installed CS2, and only the main floor is shown.

**Tips and Analysis** (`coach.rs`, command `coach`): what I did wrong and what to improve, by measured rules, with no AI service. Each measure is counted for the ten, as the others are who I am compared with;
`stats::add` keeps the counting in `coach\<steamid>\`, and the tips are made from it in the language of now. Who sees whom is ours: from the eyes to six points of the body, against the walls (`walls::Sight`), the smokes and the flashes.
Only the measures that go along with playing better in the other rounds of the same match are counted (`KINDS`). Avenged teammates, leads lost, deaths alone and grenades did not, and left: do not bring them back without that proof. A tip costs what its deaths took from the chance of winning the round, less
what a teammate took back, and a death feeds only one tip. **One rule** (`group`) decides "Needs improvement" and "Great" everywhere, in the tips, the measures and the causes: 2 standard errors (`SURE`) from the middle one of the others. What is closer is in neither, and the page says so. With 1, two of each three were luck.
A match shows at most 3 to fix, the dearest first, and 2 to keep, and only the ones with plays to show. Most matches have none to fix, and it is right. The shots of a burst count as one in that error (`Tally::apart`). `real_luck` draws my matches again with the same skill in all of them and tells how many tips luck alone gives: run it after any change of the rules.
The plays of a tip leave out what was no mistake: a long burst up close, a duel without a gun in hand or with the crosshair already there.
A count without the walls of the map says so (`Facts::unread`) and is done again once they can be read; a damaged one too.
A smoke hides for 20 s at most (`CLEARS`): its number in the demo comes back in later rounds, so its end cannot be trusted alone.
The chance is the formula of `rating.rs`. Logistic regressions and small trees with health, time and bomb were tried on 439 rounds, each match tested by what the others taught: log loss of 0.501 at best against 0.507, better in 15 of 22 matches. Too little to change it; try again with more demos.

The Analysis card in Stats opens a short summary of recent matches. It lists areas to improve before strengths. Detailed plays remain on the match page.
- **Why I died** (`Stand`, `causes`): one cause for each death, from how the two stood when they came into view. The weights are a logistic regression on 2992 duels of 22 matches: do not change one alone. One clearly more common than among the others goes to "Needs improvement" instead.
A play opens over the tab, which stays under it, hidden, to keep the scroll and the open tip.
Left out: a training goal followed match by match. The weakest measure of half of the rounds was below the middle in the other half in only 64% of the cases.
A match counted by an older version has no causes until its demo is counted again, which the Stats tab does. `real_causes` prints the counts of each match.

**Compilation of several matches:** in Matches > Downloaded, **Select several** joins the best plays in a single video. Inside, the
matches become one (`demo::join`: rounds and ticks of each one shifted). The clips stay in the folder of their match and serve any video.
The selection ends when the video starts. A match has the tag **In a video** (`pipeline::made`) while a video with it, Shorts aside, is in the videos folder: deleting the video takes the tag from all its matches, even with the clips kept. In videos from before the demos were written down, two matches of the same map downloaded in the same minute share the folder, and the tag.

**Discord status:** shows menu, lobby, mode, map (and whether it is from the Workshop), score, kills, deaths and assists, live. The GSI gives the match, at once.
The lobby, and whether the match is Premier or Competitive, come from the public card of the Steam profile (`presence.rs`), read every 15 s only with CS2 open and the status on.
It needs public game details; without them, only what the GSI says shows up. How many are in the lobby and whether a match is being searched for, neither of them tells:
Steam does not give an account's own status to another program (`GetFriendRichPresence` comes back empty). The name and image come from the
"Clipping with CS2" application (`ID` in `discord.rs`), edited at discord.com/developers/applications.

**Update** (`update.rs`): when the app opens, it looks for a higher version in the project's GitHub Releases and a notice comes down from the top. It never downloads or installs before the person clicks **Update**
(the button in Settings > Application brings the same notice). Then it downloads `CS2Highlights-Setup.exe`, checks the SHA-256 and
installs over the folder it runs from, after video creation, downloads and uploads finish.
The installer, run with `/SILENT`, covers its wizard with a small window (`[Code]` of `installer.iss`): name, version and progress, in the color, theme and language of `settings.json`. It is in the installer, not in the app, so the version that arrives is the one that draws it. The colors are written again there, and a test keeps them equal to `styles.css`. Its bar has round ends, drawn pixel by pixel once and only copied after: drawn at each step, it made the update 10 s longer. To photograph it, read its DC: `PrintWindow` makes it repaint. CS2 can stay open. The project is the `origin` of Git
at the time of the build (`build.rs`); without `origin`, the app does not look.
To publish: raise `version` in `src-tauri\Cargo.toml` (the only one that counts), run the build and create a release with the tag `v<version>`, the installer
from `releases\v<version>` and the text of `notes.txt`. Do not change the name of the installer.

**Accounts:** Settings > Accounts signs in to Steam, NCS, YouTube, Instagram and TikTok on the page of each one (`accounts.rs`); the session stays only in the WebView2 of this PC.
The exception is yt-dlp, which only takes a session from a file: **YouTube for yt-dlp** signs in to another account in a private window, so the first one stays as it is, and keeps its cookies in `youtube_cookies.txt`.
Without it, the session of the YouTube account is lent for each download (`youtube_cookies_conta.txt`). Signing out deletes the file. Never read cookies on the main thread (a command without `async`): the app freezes.

**Changing a folder** (`folders.rs`, `useFolders`), of the videos, songs, clips, replays or recordings: after a warning with how many files, all that the app keeps in the old one goes along, and the list of videos and the chosen song follow.
Only what is of the app: the folders of the matches by their name, clips, replays and recordings by theirs, and the MP3, MP4 and credits of the folder of songs. To another disk, each original leaves only after its copy is whole; nothing is written over.
The main window learns the new folder before the first file moves (event `folders`), as it is the one that writes the settings. Quitting stops the copy, and what did not move stays in the old folder.
Not while something is recorded or downloaded. Canceling the warning leaves the folder as it was.

**Settings:** the Settings tab has only what is general (application, Discord, accounts, dependencies, programs). What belongs to one tab is in the **Settings** button at its top
(`Options` in `ui.tsx`, a panel beside the page): `VideoSettings` in Matches, a match and Videos, `ClipSettings` in Clips.

**Optimization** (`optimize.rs`): only what can be undone or was disposable. The person's CS2 is never touched: `trim` skips it by name.
The first cards show the use of CPU, GPU, RAM and VRAM, with the clock and the GB. The RAM button opens a short copy of the app as administrator (`--clean-ram`): it gives back the idle memory of the other programs and empties the standby list. The temporary folders keep what is in use, links, the app's own folders and what changed in the last 24 h. The power plan, Game Mode and GPU scheduling are only shown, with a button to the page of Windows that changes them.
`clips.rs` tells when CS2 opens: the person's has a window on this desktop, the hidden one does not. The event `load` (every second, with the tab or CS2 open) has the use of CPU, GPU and RAM
and the temperature of the GPU, from Windows and the driver's own library (ADL or NVML; without them, the Windows counters give only the use). There is no temperature of the CPU: Windows does not give it on most PCs.
When CS2 opens, if turned on: `calm` puts the other programs of the person in the efficiency mode of Windows (not Discord, Steam, sound nor recorders: `needed`), looks again every 15 s for the ones opened later and gives each one back the priority it had, and `overclock` starts AMD's own
automatic overclock of the graphics card by ADLX, which comes with the driver. Both are undone when CS2 closes. The overclock only starts on a card as from the factory, because undoing it is AMD's reset,
and the file `overclock` in the data folder has it undone even if the app died. The hidden CS2 turns none of them on.
Saving the settings with CS2 open changes both at once (`changed`). A card with a tuning that is not ours is `taken`: the row says it, and its switch stays off.
The overclock of the processor is a row with the steps and a button that opens AMD Software (`amd_software`), shown only with a Ryzen and that program: AMD gives no API for it, it needs a restart and stays on outside CS2.
Never write to the processor by the driver of Ryzen Master: it is not documented and can change the BIOS.
**FPS in CS2** (`fps.rs`) only reads: the processor, the RAM modules (SMBIOS), the video settings of CS2 that cost fps (with what 9Erza measured) and, from the use of the GPU in the last match, whether the processor or the graphics card holds the fps.
When CS2 opens, `cams::forget` drops the maps and tracks kept in memory; with the window minimized or hidden, WebView2 goes to its low memory level (`rest`)
and is told that nobody sees it (`sync_visibility`): it does not find out by itself, and would go on drawing.
Left out on purpose: priority of CS2, registry, services, shader cache and Prefetch.

**Theme:** light, dark or as Windows (`theme`). Every color is a `light-dark()`, and `color-scheme` is in charge: the player is always
dark. The `target` of Vite has to be `chrome123` or newer; below that the colors are rewritten and the player gets dark text, only in the built app.
**Appearance** (Settings, `paint` in `main.tsx`): `accent` is the color of the app, one of `ACCENTS` (`ui.tsx`), with what each one changes in `styles.css` by `data-accent`; every text keeps a contrast of 4.5 or more, so measure a new one.
`less_motion` stops the animations of CSS and of Motion (`MotionGlobalConfig`).
A window taller than wide (`orientation: portrait`, a monitor on its side) puts the sections in a narrow column, and in Nades the video and the list go under the map.
`zoom` is the size of everything, in percent (`ZOOMS`), by the zoom of WebView2 itself; Ctrl +, Ctrl − and Ctrl 0 change the same setting. The frame of the window is the one of Windows, and its
smallest size is 600 x 420 with any zoom. A place of the page that goes to the engine has to be in pixels of the screen: times `devicePixelRatio`, as in `Songs.tsx`.
The component finish (`glass`, `html.liquid` or `html.flat`) is independent of the live desktop background (`glass_background`, `html.desktop`). Both inherit the old preference on upgrade.
The desktop background uses `glass.rs` and `glass.ts`. It fades in and out over Mica, which stays under it, in half a second (`FADE`), and the page along with it by a view transition (`melt`). Windows itself draws what is behind the window, as in Alt+Tab: the engine only says which windows are there and where, and a composition
under the page shows each one live, with a light blur (`BLUR`) and a curve that holds back only what would hide the text (`curve`): what is bright on the dark theme, what is dark on the light one. With it and the tones of `styles.css`,
every text keeps its 4.5 even over a white window: measure again if you change one of them. The function that shows a window live has no name (number 147 of dwmapi.dll). Where it fails, Acrylic takes its place (`html.frosted`);
the file `glass` in the data folder, left by a crash, keeps it from being tried again. `real_glass` tells whether this Windows has it.
The menus, bars and windows over the page bend what is under them (`PANES`): an SVG filter of their size in `backdrop-filter`, by Snell's law, never glass over glass. With the transparency of Windows off, there is no glass.
Given up: a picture of the screen, which a page can bend but is always late, and the person sees it; the blur of `SetWindowCompositionAttribute`, black in Windows 11; plain transparency, as sharp text behind makes the app hard to read.

**Videos:** Videos and Shorts sub-tabs. Deleting, one or several, sends them to the Recycle Bin and leaves the separate clips. **Make Shorts** (`pipeline::reel`) lists the rounds that still
have clips, for the person to choose, and uses them without opening CS2. It needs the demo: the `.json` beside the video tells which one; in older ones, the date and map of the folder.
The description is the name of the song, with the credit NCS asks for, and the hashtags.
**Post** opens the upload page of Instagram or TikTok in a window of the app (`open_upload`) and copies the address of the video; the person posts. Instagram has no page for it: its button Create does.
On YouTube the app publishes by itself (below), once the person has put their keys in the settings; **Post on the site** does it as in the others.
These windows need `disable_drag_drop_handler`, or Tauri keeps the files dropped there and the site never sees them.

**Publish on YouTube** (`youtube.rs`, `Publish.tsx`): **Post > YouTube** shows the thumbnail, the texts, the channel, the visibility and whether it is for kids; nothing leaves the PC before the click on **Publish**.
The sign-in is in the person's own browser, as Google refuses the windows of apps, and its answer comes to a door of `127.0.0.1` (PKCE and `state`). The two permissions are sending videos and reading the channel.
The requests go by the curl of Windows, with the keys by its input, never on its command line. One video at a time; when the internet drops, the app asks YouTube how much arrived and goes on from there.
The visibility always goes in the request: without it YouTube makes the video public. The thumbnail goes after the video, and YouTube only takes the one of a Short once it is processed, so the app waits.
The keys are the person's own, from Google Cloud: they put them in **Settings > Publish on YouTube**, and the app keeps them only after Google says they are good (`check`). None goes inside the program: it is public, and whoever took them
from it would use up the 100 videos a day of that project. While the project is in "Testing", a sign-in lasts 7 days.

**Fonts in the title:** select a part and choose it in **Font**. They are Unicode letters: they stay the same when pasted on YouTube, and
each one counts as 2 of the 100 characters.

**Thumbnails:** "Speed", "Classic" and "Call" use two pictures taken in CS2 (with and without the weapon, in `thumbnails\scenes`) to cut out the weapon.
"Hero", "Clean", "Studio", "Poster" and "Label" use your player seen from in front: a still HLAE camera (`portrait` in `cs2.rs`)
photographs them at the shot, without particles, together with `playersMatte`, which cuts them out (`_eu.png` and `_eu_m.png`).
In a compilation of different maps seven more come in, with 2 or 3 maps mixed (`blend` in `thumbs.ts`) and the kills above the number of matches.
The pictures come from the folder of each match (`places` in `pipeline.rs`), and the recording takes at least one per match. With more than 2 matches, the person chooses the maps on the video's screen.
"One player per map" needs the picture of the player in all the chosen ones; "Player in the number", a total of two digits.
A Short has the same styles in 9:16 (1080x1920), drawn when its page opens: `TALL` in `thumbs.ts` has the ones whose text goes to another place, and the others only follow the size of the picture (`W`, `H`).
They are its own (`short_2-thumb_01_…`), while the videos of a run share theirs (`thumb_01_…`), and leave with it. The bottom stays free of text that matters: the sites write over it.
The styles follow the CS2 highlights channels. The colors can be changed in any video. The round of the background, only while the app is not closed
after the recording.

### Scheduling a YouTube upload

`Publish.tsx` takes the Windows local date and time and sends UTC to `youtube.rs`.
Schedule uploads the file immediately as private with `status.publishAt`. YouTube
publishes it later, even with the app closed. Reject a past time in the form
and check again before creating the upload. An elapsed date could publish immediately.
For a scheduled upload, `upload` checks the UTC deadline (`due`) before sending or resuming.
It keeps 10 s in hand and sets curl's `max-time` to the time left. If the file cannot finish in time,
stop sending and ask for a later time.
After YouTube accepts it, `library.rs` keeps the video ID and UTC `publish_at` in
`%APPDATA%\CS2HighlightGenerator\videos_salvos.json`. Videos shows the time in
the local zone. Changes made separately in Studio are not synced.
Use simulated requests and dates crossing midnight for tests. Never publish a test video.

### Overlay

The opt-in Alt+G shortcut creates a separate Tauri window on the cursor monitor. Closing it with Esc only hides the window (`overlay.rs`): the page stays drawn in the memory of the graphics card, so opening again shows what was there in 12 ms instead of loading for 0.9 s, with a sixth of the processor. It costs about 200 MB of RAM and of VRAM while the app is open. WebView2 is not told that it is hidden, or it would throw the picture away; the page is told (`window-shown`, `watchShown`) and stops its videos, the preview and the charts by itself: anything new that moves in the overlay has to do the same. When CS2 opens, `warm` leaves the window ready. It is made again only when the app starts (just the toolbar shows), the language changes or its page crashes. The size of the panel (`size`, 50 to 100) is a percent of the monitor; what is inside follows the panel by container queries, never by the size of the window (`vw`, `@media`), and the preview in the settings uses the same CSS. The overlay loads controls on demand and shares the main settings writer via BroadcastChannel. Keep the clip library and saved replays out of this window. The replay preview captures only the selected app and offers to restore it if minimized.
The title renderer in `clutch/violet.rs` uses the weapon mask and vector outlines. Keep the corresponding animated previews in `src/titles` in sync when changing a style.

### Nades

`Nades.tsx` loads the public CSNADES.gg sitemap and a map at a time through
`nades.rs`. The cache lives in `%APPDATA%\CS2HighlightGenerator\nades` (or under
`CS2HL_DATA` in an isolated run). Keep the sitemap, group JSON and
positions for personal use only. Never include site content in Git,
installers, test fixtures or release assets. Use invented data for tests.

The tab opens on a card for each map. A map shows its radar with a dot where each lineup lands (`throwTo`, thousandths of the
site's own radar picture, which has another crop than the one of CS2): orange for T, blue for CT, both for either, with the kind drawn
in it. Lineups less than `NEAR` apart share a dot; clicking it shows where each is thrown from. `nade_radars` keeps only the address of the
picture of each floor. Community lineups have no place: they are only in the list.

Selecting a lineup streams WebM with MP4 fallback from assets.csnades.gg in
the app's video element: 1080p, or 1440p when it is shown wider than 1300 pixels. Never embed a site, mirror media or store MP4s.
Cache only catalog and practice metadata. Copy numeric setpos and setang
commands without executing them. For a community lineup, request the public
community JSON on selection. Play its YouTube IDs in the official embedded
player, respecting start and end times. Never embed the CSNADES page.
Keep a manual source link available when a clip cannot play.
Serialize requests, pause between them,
and stop on denial or a challenge. Favorites live in localStorage.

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
- it still writes to the folder of the Steam cloud, and once left there the settings CS2 comes with: `Kept` keeps the files of the person before it opens and puts them back after it closes,
  or when the app opens again (`recover_settings`), and the hidden CS2 is given their settings (`setting_commands`). Never record without it;
- it runs on another Windows desktop (`CreateDesktopW`), where neither the game nor the DemoTools2 menu shows up;
- it is tied to the app by a Job Object: if the app closes, the hidden CS2 closes with it;
- in a compilation the same CS2 goes from one match to the next by `playdemo` (`Session::next`), in 13 s instead of the 36 s of opening it; it opens again only if that fails.
  The playback bar is shown only in the first demo: `demoui` is a toggle, and sent again it would bring the bar into the clips.

### Verified behavior of CS2

| Item | Result |
|---|---|
| Name of the demo | `match730_<outcomeid:021>_<…>_<…>.dem`; the share code is matched by the outcomeid. |
| Signed-in account | `ActiveUser` in the registry keeps the old value after Steam closes; it only counts if `pid` is the one of the open Steam. |
| Seek before "Host activate: Playing Demo" | **Crashes CS2**; the app waits for that line. |
| `spec_player_by_accountid` | Does not exist. The app uses `spec_player <slot+1>` and confirms by "TrueView active for slot N". |
| Demo from before the last CS2 update | The console says "TrueView is DISABLED" and does not confirm the camera; it is right anyway, and the app does not wait. |
| HUD in a demo | CS2 shows the spectator one. `dt2_pov 1` changes to the player's, but locks on who is on camera: it turns on after `spec_player` and off before each seek. |
| End of the match | The victory screen opens at the tick of the last kill: the app hides it (`mirv_panorama panelStyle panelId=EndOfMatch`). About 0.5 s later the camera goes to the winners; the app stops before that and holds the frame for 0.75 s. After that the camera does not come back even with a seek, so the demo is loaded again if a clip is still missing. |
| Seek with the player blind | The flash becomes a pink checkerboard; the app starts playing the demo before it. |
| Saved cvars (`r_show_build_info`…) | CS2 sends part of them to the Steam cloud; the session restores the original values before closing. |

**Any CS2 update can break HLAE until a new version comes out.** In that case, download the new HLAE and set its folder in the
settings, or change the method to "Script for OBS".
