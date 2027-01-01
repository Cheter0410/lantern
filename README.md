# Lantern

Presentation playback for live shows. Opens PowerPoint files and plays them on a display and over NDI,
slide by slide with GO or on timecode. It is a playback tool, not an editor: the presentation is made
in PowerPoint, Keynote or LibreOffice. Written in Rust (egui), for macOS, Windows and Linux.

- **PowerPoint as it looks:** LibreOffice turns the file into a PDF once (cached by file content),
  Lantern renders every slide in the output resolution. Also `.ppt`, `.odp`, `.key` and plain PDFs
  and pictures (PNG, JPEG, WebP, BMP, GIF: a show of one slide), those without LibreOffice. If LibreOffice is missing, Lantern installs it with one click.
- **Live layout:** slide list with thumbnails, *On air* and *Next*, big GO+ and GO− (one slide back), blackout and reset (set apart on the right, blackout in red; on a row of their own in narrow windows), speaker
  notes, time on the slide, clock and timecode.
- **Builds:** shapes and bullet points that come with a click in PowerPoint come with GO, step by
  step, before the next slide: they fade, fly, float, wipe, zoom or turn in (and out) as set there.
- **Several presentations in one show:** *Add presentation* below the slide list puts another file
  (PowerPoint, PDF, picture …) after the last slide; GO runs from one into the next without a gap.
  *Replace* in its heading (*Replace presentation* below the list when there is only one) puts another file, such as
  a newer version, in its place: slides found again by title and order keep their timecode and other settings.
  Slides are numbered through the whole show. A file that can't be opened is black and keeps its place.
- **Order and skipping:** drag a slide in the list, or *Earlier* / *Later* in its settings. The new
  order also goes into the presentation itself (`.pptx`, `.odp`); the file from before is kept in the
  folder `Backups` next to it. For other files (PDF, Keynote …) the order is kept in the show.
  *Skip* lets GO pass a slide by.
- **Finding slides:** the search above the list looks through titles, texts and notes (Ctrl/Cmd+F);
  or type a slide number and press Enter.
- **Per slide:** triggered with **GO** (button, clicker, keyboard, OSC, Show Master) or at a
  **timecode keyframe**; transition as in the file, cut, fade, or another
  effect (push, wipe, cover, uncover, split, zoom, dissolve …) with its own direction and length.
- **Morph:** pictures, shapes and text that are on both slides move, grow and turn to their new place.
- **Timecode in:** LTC on any audio input, MIDI timecode (MTC) on a MIDI input of this computer
  (e.g. the IAC bus on a Mac, loopMIDI on Windows, or a USB interface), or MTC over RTP-MIDI (Bonjour,
  so Show Master and Macs find the session "Lantern"). Jumps back locate to the right slide.
- **Outputs:** full-screen on any display, or on several at once with the same picture (*Also on*);
  pure picture: no cursor, no symbols, no menus. And NDI
  (needs the NDI runtime, e.g. with NDI Tools from ndi.video).
- **Preview output:** the next slide (what the next GO brings, build steps too) as a plain full picture on a
  display of its own, as its own NDI source, or both, apart from the output (Settings › Output). A blackout does
  not touch it; it is never shown on a display of the output.
- **Test picture:** Settings › Output switches the outputs to a moving test picture in their own
  resolution (geometry, cropping, levels, sharpness, frame counter, clock, timecode, dropped frames
  and delay, smooth motion for judder and tearing); the top bar shows it is on air and turns it off.
- **Stage display:** for the speaker or stage manager on a display of its own (Settings › Stage):
  time, slide, timecode and a countdown, a message from the operator, the slide now and next, and
  the notes in large type. Messages and the countdown are set under the notes (also in Live), in
  Settings › Stage, from the web remote or over OSC. The stage display can also go out as its own
  NDI source (720p or 1080p, sent only while a receiver watches – about 60 / 120 Mbit/s each) and
  opens in any browser at `http://lantern.local:<port>/stage`, e.g. on an iPad (a few KB/s).
- **Web remote:** a page for a phone or tablet in the same network (Settings › Network, with a QR
  code): GO+, GO−, Blackout, the slide now and next, notes, video play / pause, the countdown and
  stage messages; optional PIN. The page says when it has lost Lantern, and other web pages cannot
  press its buttons. Lantern announces itself as `lantern.local` (mDNS). On a computer
  the page fits the window without scrolling.
- **Show log:** every cue with time of day, timecode and how it came (GO, timecode, OSC, web
  remote), blackout, videos, stage messages, problems and when they were fixed, and notes typed in
  live; written to `Logs/<date>.txt` in the show folder (Ctrl/Cmd+L).
- **Output health:** a badge in the top bar when something is wrong – display not connected or
  covering the Lantern window, no output, NDI not sending or without a receiver, timecode missing or
  stopped, sound device gone – with what to do and a way to the settings. A sound device that is
  unplugged is opened again by itself when it is back; videos play on meanwhile.
- **Frame rate:** by default the highest the display supports (Settings › Output › Frame rate), or a
  fixed rate.
- **Remote control (OSC, UDP 53100):** `/lantern/go`, `/lantern/back`, `/lantern/slide <n>`,
  `/lantern/first`, `/lantern/blackout [0|1]`, `/lantern/testpicture [0|1]` (not in Live), `/lantern/reset` (or `/clear`); for the live slide's video or sound
  `/lantern/video/play`, `/video/pause`, `/video/toggle`, `/video/restart`, `/video/seek <s>`,
  `/video/skip <±s>`; for the stage display `/lantern/stage/message "text"`, `/stage/clear`,
  `/lantern/timer/start`, `/timer/pause`, `/timer/toggle`, `/timer/reset [minutes]`. With 0 as
  the first value the triggers do nothing, so a button may send 0 when it is let go.
  Over the slides: `/lantern/pausepicture [0|1]`, `/lantern/title <n>` (0 = none), `/title/off`,
  `/title/text "name" "role"`, `/lantern/logo [0|1]`, `/lantern/clock [0|1]`; `/lantern/auto [0|1]` stops and starts
  timed slides, `/lantern/presentation <n>` goes to the first slide of a presentation.
- **Pause picture:** one button (key H, OSC, web remote) shows a picture instead of the slides; the show stays where
  it is, GO works behind it, a playing video waits and goes on.
- **Timed slides:** per slide *Goes on* after a time, or after the time set in PowerPoint; *Go round* begins the
  presentation again after its last slide (sponsors, admission). A button stops them; a blackout or the pause picture
  does too. GO always goes on by hand, also out of the loop.
- **Over the slides (Settings › Graphics):** names with what the person does (lower thirds), a logo, and a clock or the
  stage countdown, on the displays and in NDI. In Live the clock button takes two clicks to switch it on. They can also go out alone as an NDI source with transparency, for a
  video mixer.
- **Fitted picture (Settings › Picture):** for each display the corners can be pulled into place (keystone), the
  picture moved, its edges cut off and its brightness lowered. NDI stays as it is.
- **On another computer:** Lantern announces itself on the network (Bonjour, `_lantern._udp`); in
  Show Master the Lantern cue lists it under *Network*. Settings › Network shows the name and the IP
  address. Timecode comes over the network too (RTP-MIDI), or as LTC by cable.
- **Start screen and show folders:** Lantern starts with *New show*, *Open show*, *Migrate older
  show* and the recent shows. A new show is a folder at a place you choose, holding the presentation
  (copied or moved there) and `<Show name>.lantern` – copy, back up or take it to another computer as
  one piece. A setup wizard then goes through the output (display, NDI, frame rate, test picture),
  the sound (device, channels, output test) and the timecode before the main window opens.
  *Migrate* turns an older show (`talk.pptx` with `talk.lantern` next to it) into a show folder,
  with all its settings. *Shows* in the top bar goes back to the start screen.
- A changed presentation is noticed and can be reloaded without losing the slide settings. A
  presentation opened on its own still keeps its settings next to it (`talk.pptx` → `talk.lantern`).
  Slide settings follow their slides when some were added, removed or moved. A damaged show file is
  kept as `talk.damaged.lantern`, and Lantern says so.

Keys: Space, →, ↓, Page Down, Enter, N = GO+ · ←, ↑, Page Up, Backspace, P = GO− · B or . = blackout · H = pause picture · K = play / pause the video ·
Home = first slide · digits, then Enter = that slide · Ctrl/⌘+F = find · Esc = close the slide settings · Ctrl/⌘+O = open · Ctrl/⌘+R = read the file again ·
Ctrl/⌘+E = switch between Edit and Live. With a button or slider in focus (Tab), Space, Enter and the arrow
keys work that one instead; Esc lets go of it.

**Edit and Live:** in *Live* (top right) the show is locked against accidental changes: no slide
settings, no opening, reloading or dropping files, settings only to look at. GO, back, blackout,
timecode and OSC work as always. Closing the window asks first. The mode is kept across restarts.

**Videos in slides:** a video in a PowerPoint slide plays in its place on the display and over NDI,
with its sound. As in the file it starts by itself or with a click; per slide it can also start
automatically or wait for GO (the GO button then says *Play video*), and at its end hold the last
frame, loop or go on to the next slide. Volume per video, the sound fades out with the slide
(Settings › Audio › Fade). In Live a *Video* cell shows the time left and the sound level. Sounds
(audio clips) in slides play the same way. Under the Live picture a transport bar controls the live
slide's video or sound: back to the start, ±10 s, play / pause (key K) and a timeline to click or drag.
Lantern plays videos with FFmpeg, which the packages bring along (see `packaging/FFMPEG.txt`);
when built from source it uses an installed `ffmpeg` (e.g. `brew install ffmpeg`).

**Sound (Settings › Audio):** output device, stereo or mono and on which channels (e.g. 3–4 of an
8-channel interface), sample rate (44.1 to 96 kHz or the device's own), fade length, an output test
(a voice names each output, then a subwoofer test) and a level meter. With NDI on, the sound goes along with the picture too.

**What moves:** PowerPoint's effects in space (cube, page curl, vortex …) are played as the nearest flat one or as a
fade. Morph moves whole pictures, shapes and text boxes; it does not reshape letters or outlines, and a shape that
changes its look becomes the new one on the way. Motion paths and emphasis (grow, spin, pulse, teeter, blink, new
colours, transparency, bold, italic, underline) play too, and animations that begin by themselves start once the slide
is on the outputs. What is repeated without end goes on until the next slide, or until the next click if PowerPoint has
it so. Not played: a single paragraph that would stay in another place, and Morph from a slide with see-through shapes
(it fades). Lantern prepares the next moves ahead; with GO pressed faster than
that a step fades, it never waits.


## NDI

NDI output uses the NDI runtime installed on the computer (NDI Tools from
[ndi.video](https://ndi.video/tools/)); Lantern does not ship it. NDI® is a registered trademark of
Vizrt NDI AB. Lantern is not a product of Vizrt NDI AB. The NDI runtime has its own licence
([NDI SDK licence](https://ndi.link/ndisdk_license)); the terms that apply to the NDI parts are in
[NOTICE](NOTICE).

## Build and install

The ready Linux package runs on Ubuntu 22.04 and newer, and on other distributions with glibc 2.31 or newer.

Linux (no sudo: it goes into `~/.local/share/showtime-suite/apps`, the folder Showtime Suite installs all apps
into; run it again to update, `./install.sh --uninstall` removes it):

```bash
./install.sh
```

macOS:

```bash
bash install-mac.sh
```

## Release

```bash
./release.sh
```

See the release guide of Show Master (`docs/release-anleitung.md`); Lantern works the same way and
publishes to `Cheter0410/lantern-releases`.
