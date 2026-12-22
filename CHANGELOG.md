# Changelog

All notable changes to Arcade Box. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **Engines say what to install.** On Linux, an engine that isn't found names its package for Arch, Debian, Ubuntu and
  Fedora.
- Connected apps includes Arcade Control's icon and name.

### Changed

- Tool cards use their whole width for the description and show up to three lines of it; the full text is in the
  tooltip. On a touch screen the star is always visible.
- Flow templates and flow cards line up: titles keep one distance to their text, and a card's buttons start at its edge.
- The sidebar shows "Converters & Calculators" in full.
- Settings › Connected apps says what Box does with each app, not the app's own slogan.
- "Color" is spelled one way in tool names, options and messages, so searching `color` marks the Color Converter too.
  Searching `colour` still finds it.
- The empty Plugins page looks like the other empty pages.

### Fixed

- On Linux and macOS, Arcade Tools opened from Box no longer stays in the process list after it closes.
- wasmtime 36.0.25, for two security advisories (RUSTSEC-2026-0691 and RUSTSEC-2026-0693) in the engine that runs
  plugins.

## [1.4.0] - 2026-12-15

### Added

- **Sounds.** A job that takes a moment is heard starting, each finished step of a batch ticks, and it ends with a
  done or failure sound; a job that finishes at once makes one short sound, and Undo has its own. Cancelling is silent.
  Sounds follow the setting for all Arcade apps and the system's own volume and mute; Settings › General has Box's own
  Sounds, Volume and Frequent sounds.

## [1.3.0] - 2026-12-15

### Added

- **Search learns what you use.** Among tools that match your words equally well, the ones you open and run most often
  and most lately come first, and a tool you picked for the same words before moves up (typing `col` remembers what you
  opened after `color`). The order of kinds of match stays as it was: an exact name or alias, then whole words of the
  name or keywords, then parts of words. A favorite or a frequent tool never jumps over an exact name. Only short
  search words are remembered, on this device; Settings › Privacy › **Forget** clears it, keeping favorites and history.
- **Frequently used** on the empty Island: the tools you use most and most lately, after your favorites, in place of
  the plain recent list.
- **The matched letters are marked** in search results, in the name and the description.
- Screen tools and Clipboard History say which Arcade app does them better when it isn't installed, and offer to
  install it through Arcade Tools (Lens for Screenshot, Screen QR, Screen OCR, Screen Color Picker, Pin and Screen
  Ruler; Clipboard for Clipboard History), as Process Finder offers Control.

- **Box tools in Arcade Find** (Link 1.4 search provider): Find lists matching tools, and picking one opens it in the
  Island.
- **A finished job is a result card**: drag the file out, Copy an image, Pin it (Arcade Lens), Send to Shelf, Open in
  Look and Show in folder, with the rest under More. An action shows only when its app is installed with Link on.
  With the card focused, P, S, Space and Ctrl+C do the same.
- **What's new** card on the dashboard after an update, once per version; a new install skips it.
- **Tray › Troubleshooting** holds Restart and About.
- **Windows material** (Windows 11): Settings › General can put Mica behind the dashboard sidebar. Off by default.
- Link status and `--status` report how long the Island takes to show (`firstFrameMs`: last and p95 of the last 20),
  and pressing Box's shortcut announces `shortcut.used` for Arcade Tools' tour.

### Changed

- **Search results show two lines of description** instead of cutting it off at one. Every result row is the same
  height, so the arrow keys move by an even step.
- **Motion follows the Arcade motion spec.** The Island appears in 160 ms from 97% size and fades out in 100 ms (it
  hid after 140 ms before); typing no longer slides the card or fades the result list in; quick tools' results update
  without fading as you type; opening a tool fades in 120 ms. Reduced motion turns all of it off, the tool page's
  fade included.
- **New macOS installs use ⇧⌘Space** (Arcade's macOS shortcut family): ⌥⌘Space opens Finder's search window and
  ⌃⌥Space switches input sources. A shortcut you chose is kept.

### Fixed

- **The shortcut recorder sees Super on Linux.** WebKitGTK reports the Super key but never marks it as held on the
  next key, so Super+Alt+K was recorded as Alt+K. The recorder now remembers that Super is down.
- **"Take it from Box" works.** Another app asking Box to give up its shortcut (an empty accelerator, Link 1.4) was
  refused as invalid, so Box's key could never be taken. Box now clears it, registers nothing, keeps it cleared after a
  restart and lists it with an empty accelerator.
- **The shortcut recorder follows Link 1.4.** A key another Arcade app uses says "Arcade Control already uses
  Ctrl+Alt+P." with **Take it from Control**; known system shortcuts and keys another program holds are named too.
  Backspace clears the shortcut ("No shortcut"). On Windows the recorder uses Link's keyboard hook, so Win
  combinations and Print can be picked. Box now uses Arcade Link 1.4's conflict check (`hotkeys`).
- **Settings shows the saved key when the desktop can't register it** (no GlobalShortcuts portal), next to the
  warning, instead of "No shortcut", and in Box's spelling (Ctrl Alt Space, not CTRL ALT space).

## [1.2.1] - 2026-12-11

### Changed

- **Process Finder, System Information and Folder Size Analyzer hand off to Arcade Control.** When Control is
  installed, running one from Box opens it in Control: the processes popup with your search, the System page, or
  Storage at the folder. Flows that use Process Finder or System Information get the same JSON from Control's
  `control.process-list` and `control.sysinfo`. Without Control, Box's own tools still run, and the tool offers
  "Install Arcade Control" through Arcade Tools. Duplicate File Finder stays in Box.

### Fixed

- **File-producing CLI tools no longer crash with a stack overflow on Windows.** Replaced five 1 MiB stack-allocated
  byte arrays in file-grant, artifact, image, PDF, and web hashing paths with heap buffers so tools such as QR/barcode
  generation, PDF conversion, and speech run within Windows' 1 MiB default thread stack.
- **Per-user browsers on Windows are now detected** by checking `%LOCALAPPDATA%` and `%LOCALAPPDATA%\Programs` in
  addition to Program Files.
- **Windows installer now creates an `arcade-box.cmd` CLI shim** under `%LOCALAPPDATA%\Arcade\bin` and cleans it up on
  uninstall.
- **Opening the Dashboard hides the Island** so the always-on-top Island no longer covers the Dashboard title bar.
- **Windows title bars follow the selected Light or Dark theme** on Dashboard open and when switching themes in
  Settings.
- **CLI `--file` now reads UTF-8 text for text-only tools**, desktop-only `arcade.system.*` tools return a clear error
  when invoked from the terminal, and UTF-8 BOMs in JSON input files and stdin are stripped.

## [1.2.0] - 2026-12-02

### Added

- **Each kind of tool gets the page that suits it**, chosen from what the tool takes and gives, so new tools land on
  the right page too. Quick text tools (Change case, JSON, Regex, calculators, converters…) show their result as you
  type, beside the input when the Island is wide, with no Run button. Screen tools show one status line and one big
  button. The media downloader shows a preview card (title, channel, length, best quality, about how big) before
  anything downloads, with Save to always in view.
- **A job card** in the Island and on the Jobs page: what it works on, its steps (Video → Audio → Joining) with the
  current one marked, a bar that only moves forward, size, speed and time left, and Cancel; when it ends, Open, Show
  in folder or Try again. The Jobs page lists running and finished jobs separately.
- **A notification when a long job ends** while Box isn't in front (jobs over 12 seconds; quiet otherwise).
- **Drag files in and out.** Drop files from your file manager onto the Island: an open tool takes them, otherwise
  the search shows the tools that can. Drag a finished file from its card into a folder or another app.
- **Changes to your files** on the Flows page: every file a flow moved or renamed, with Undo (Ctrl+Z undoes the
  newest).
- **Flows can start when another Arcade app does something** (When another Arcade app…), such as Lens capturing text
  or a file added to Shelf, with what it made as the flow's input.
- Search inside Settings. Ctrl+, opens Settings from anywhere in Box.

### Changed

- Errors read in plain words with what to do, such as a site's robot check or a missing engine.
- Forms open with at most four main choices; the rest are under More options (downloader, watermark, QR and barcode,
  PDF protect, encrypt, CSV and others).
- The dashboard reopens at the size and on the page you left it.
- Live results don't fill your history: one entry per visit to a tool.
- Built on Arcade Link 1.2.0.

### Fixed

- **Open dashboard no longer freezes Box on Windows.** The dashboard (and the Island, and pinned images) were created
  inside the click's own WebView2 callback, which locks the UI thread on Windows; they are now created once that
  callback has returned.
- **On Windows the Island is always-on-top only while it is shown.**
- **Box's log now says when things happened:** start (with version), Island and dashboard lines carry the time.
- **PDF Split no longer offers itself for images**, which it can't split.
- Calculators no longer show an empty strip above their fields.
- Screen OCR no longer says "unavailable" three ways while still checking.

## [1.1.0] - 2026-12-01

### Added

- **Flows** (the Pipelines page, renamed). Build a flow on a canvas: drag blocks, draw wires from a dot on the right
  of one block to the dot on the left of the next. Logic blocks: **If** (name, extension, type, size or text; Yes and
  No outputs), **Wait**, **Merge** and **Save to folder**. A flow can start by itself: when a file lands in a folder
  (once it stops growing; unfinished downloads and Box's own results are skipped), on a schedule (every N minutes or
  hours, daily or weekly at a time), when you copy text, or when Box starts. Each flow has an on/off switch and a log
  of its last runs; a flow that starts more than 20 times in a minute switches itself off. Test runs show which
  blocks ran, and seven templates get you started. Saved flows still run from search, Wheel, Find and Link.
- Flow result blocks: **Move to folder** and **Rename** (they act on your file itself, such as the one that landed in
  the watched folder; `{date} {name}` style names), **Add to a file** (one line per run in a text or CSV file),
  **Notify** (a desktop notification) and **Open** (in its usual app).
- New tools, for flows and on their own: **Extract from Text** (emails, links, phone numbers, numbers, hashtags or
  your own pattern), **Fill a Template** (`{text}`, `{first}`, `{date}`…), **JSON Query** (`items[*].name`) and
  **Web Request** (the text or JSON a web address returns, to query or check in a flow).
- Open Flows from the tray menu (**Open flows**) or with `arcade-desktop --flows`; `--pipelines` still works.

### Changed

- Built on Arcade Link 1.1.4.

### Fixed

- **Windows: no more console windows.** Every program Box starts (FFmpeg, qpdf, libvips, Tesseract, ImageMagick,
  PowerShell, taskkill…) now starts without a console window. Before, each tool run flashed one, and a screen
  recording kept FFmpeg's open the whole time. A lint now rejects starting a program any other way.
- The Island no longer jumps or flickers while it resizes: size changes go through one queue, grow at once and shrink
  only after the content settles.
- The dashboard stays responsive: slow requests (tools, history, clipboard, plugins) no longer run on the window's
  thread.
- Clipboard history with hundreds of items no longer freezes the window: rows appear as you scroll, and image
  previews and long text are drawn only when you see them.
- The main window fits every size: the sidebar becomes an icon rail below 760 px instead of a bar across the top.

## [1.0.4] - 2026-11-29

### Added

- Quick answers for the browser extension: select an amount, a quantity, a sum or a date on a web page and the Arcade entry in the right-click menu shows the answer, such as "5 mi = 8.04672 km", "12 USD = 1,002.84 INR" (in your region's currency), "6*7 = 42" or "Friday, in 26 days". Box answers at once from its own converters while it runs; currency rates are kept for six hours.
- Media Downloader has a Download audio only (MP3) preset, offered on videos and audio in the browser.

### Changed

- Built on Arcade Link 1.1.3.

## [1.0.3] - 2026-11-29

### Fixed

- On Hyprland the Island no longer gets shorter and shorter on its own, down to nothing, and reopening it fits its window to it again (so the empty space below it no longer takes clicks). Its list was sized from the window, and on Hyprland the window is fitted to the Island, so each fit made the list and then the window smaller; the Island now sizes itself from its full space every time it opens.

## [1.0.2] - 2026-11-25

### Added

- A copied link gets the tools that use links. With a video or audio link copied (YouTube, Vimeo, TikTok, X, Reddit, SoundCloud and more, or a direct .mp4/.m3u8 link), the empty Island offers Download, Transcript and Thumbnail first; a page link offers Save as PDF or picture and Markdown; a file link offers Download file. Choosing one opens the tool with the link already filled in. It doesn't run until you press Run. Before, a link only offered QR code and Change case.
- Opening Media Downloader, Transcript, Thumbnail, Page capture, Markdown or File downloader while a matching link is copied fills in the link.
- The empty Island lists your favorites and the tools you used lately, so the usual tool is one arrow key away.
- Right-clicking a video or audio on a web page (with the Arcade browser extension) offers Download, Transcript and Thumbnail, not only on links and pages.

## [1.0.1] - 2026-11-24

### Changed

- Media downloads fetch streams that come in pieces (HLS/DASH: X, Twitch, Reddit, many news sites) 4 pieces at a time instead of 1. Servers often limit each connection, so these are up to about 3x faster. Single-file downloads, most of YouTube, are unchanged.
- Progress is real for every long action. Media downloads follow yt-dlp's own progress: bytes of the total, speed and time left, which part (video, then audio) and the steps after (joining, converting). They no longer sit at a fixed number until the end. File downloads say how much has come. Captions and page images count what is done. When nothing can be measured (looking up a video, the steps of a page capture), the bar keeps moving and the note says what Box is doing.
- Download output past the output limit is no longer a failure. A long download prints more progress than the limit; only the first part is kept.
- The cookie library is updated to 0.18.3 for RUSTSEC-2026-0594 (private cookie nonces could repeat in processes that fork). Box doesn't use private cookies; the update keeps the dependency check clean.

## [1.0.0] - 2026-11-23

### Added

- Settings → About opens the third-party notices, which every package now includes.
- The calculator has an Angles setting for degrees; angles are radians by default.
- Audio and video previews play from the AppImage (WebM, Ogg, MP3, WAV, FLAC, Matroska and the MP4 container). H.264 and AAC media still does not preview.

### Changed

- Clipboard history files carry a schema version. An unreadable history file is kept aside and Box starts with an empty history instead of failing to start; fields written by a newer Box are kept.
- Uninstalling Box also removes its unpacked runtime copies.
- Switches and checkboxes show the focus ring when reached with Tab, and the narrow sidebar's category buttons have names for screen readers.
- The calculator reads `10 % 3` as a remainder, `50%` as a percentage and `100 + 10%` as 110. `!` is a factorial unless it starts `!=`.
- Calculator results round to 15 significant digits, so `sin(pi)` is 0 and `0.1 + 0.2` is 0.3.
- Converters read `1,000` and `12,345,678` with thousands separators and `1,5 m` as 1.5 m. Inside a calculator function a comma separates arguments.
- Time zone abbreviations such as `EST`, `PST` and `IST` stand for their region's zone, summer offsets included, and the label shows both (`America/New_York (EST)`). IANA names match in any case.
- Times without a date (`9:00`, `5pm`, `tomorrow 5pm`, `today at 14:00`) mean today in the source zone. Plain digits are Unix time, with the unit picked by the digit count.
- The Island opens a fresh search each time it is shown. A job started from a tool you left keeps running and stays reachable from the search's Jobs indicator.
- Sizes read the same as in the other Arcade apps (for example "1.2 MB").
- Box uses less memory while it runs in the background: a few seconds after the last window closes it ends WebKit's network process and pages out idle memory, and while a window is open it trims itself periodically.
- A background start from the AppImage runs from an unpacked copy under `<data>/arcade/runtime/`, so no FUSE helper stays running.
- Clipboard history keeps at most 64 MiB of text and image data, dropping the oldest unpinned items first.
- The plugin sandbox runs on Wasmtime 36 LTS (36.0.23), which has the fixes for the security advisories found in the previous version and in 36.0.20 (RUSTSEC-2026-0566, -0569, -0571, -0587). The zip, calamine and XLSX export libraries are updated for the same reason.
- Releases start as release candidates on a hidden test channel that Arcade Tools never offers, and are promoted to stable only after every check passes. A signed prerelease is published each night from `main`.
- Promotion to stable refuses to run without the update signing key, so nothing is published unsigned.
- Box moves to Arcade Link 1.1.0 and its shared design kit: the font stack gains the colour-emoji fonts, and a tab panel keeps its focus outline for keyboard focus.
- Other Arcade apps and the Arcade helper (Arcade's actions in your file manager) see every Box tool in full: its form, its presets as one-click actions, the engines it needs (so they can offer to install a missing one), where its results go, and search words. Box names file types exactly (CSV, JSON, SVG and subtitle files), so a subtitle file is offered the subtitle tools rather than every file tool.
- The buttons under a result ("Send to my devices", "Add to Shelf", "Add to Wheel" and the rest) come from Arcade Link's shared list of what each installed app can do, not a list built into Box: any Arcade app that takes the result is offered, best match first, the actions you hid elsewhere stay hidden, and one that needs a missing engine says so instead of disappearing. Anything that sends the result off this computer still shows it to you first.
- Each saved pipeline is offered to other apps by its own name, so it can appear in your file manager's menu like any tool. "Saved pipelines" and "Run a saved pipeline" stay available to apps that store a pipeline by its id (Arcade Wheel's slots) but are no longer offered in menus, palettes or the browser extension, where "Run a saved pipeline" had no pipeline to run.
- The Media Downloader says which file it is downloading (the video, its audio, subtitles, each item of a playlist) in Box's Jobs page and in the app that asked for the download, and other apps learn that it needs yt-dlp.

### Fixed

- Linux: the AppImage starts on Ubuntu 22.04 and other systems of that age. It was built on Ubuntu 24.04 and needed its newer C++ library.
- Linux: Restart, and any start from the installed AppImage, could hang without opening Box when the desktop did not report its colour scheme. The unpacked copy inherited settings that pointed into the AppImage's mount, which closes as the copy starts (Arcade Link 1.0.13).
- Copy in a pinned image's window works: its content security policy blocked reading the image it copies.
- The Island and dashboard run under a strict content security policy, like the pinned-image window: no remote scripts, images or connections.
- The global shortcut works on desktops with xdg-desktop-portal older than 1.19 (Ubuntu 24.04), which have no host app registry.
- On Hyprland, clicks outside the Island's card reach the window underneath.
- After Restart, Box runs from its unpacked copy again instead of from the AppImage's FUSE mount (Arcade Link 1.0.11).
- Release files are named `Arcade-Box_<version>_...` again, as in 0.x; 1.0.0-rc.1 was published under names that its checksum list and manifest did not match.
- Saving a result named after an input with a long CJK or emoji name no longer fails on the 255-byte file name limit.

## [0.4.3] - 2026-11-06

### Changed

- Clear inherited AppImage library/launcher paths when explicitly restarting Box or opening Arcade Tools from About.
- Make the catalog search shortcut open and focus Tools search from dashboard pages without a search field.
- Check real mouse-wheel and keyboard scrolling, bottom reachability, sidebar focus, page changes and search shortcuts across dashboard sizes and themes, including larger text. The native package gate checks scrolling in the real tool catalog and Settings too.

### Fixed

- Restore vertical scrolling in the dashboard content pane so the complete tool catalog and Settings remain reachable. Support keyboard scrolling and reset the pane to the top when changing pages or categories.

## [0.4.2] - 2026-11-05

### Changed

- Release closed Linux WebViews by disconnecting their retiring IPC callback, breaking Wry’s reference cycle without restarting the app. Native package checks require zero renderer processes after each close/reopen cycle.
- Gate the actual AppImage on three close/reopen cycles without a PID change; explicit Restart and Quit remain tested.

### Removed

- Remove the hidden 20-second memory-cleanup process restart after closing the Island. Release its WebView and reclaim heap pages in place, keeping background jobs, results, shortcuts and Link presence in the same resident process.

## [0.4.1] - 2026-11-03

### Changed

- Allow the dashboard to register the same trusted events as the Island, restoring Settings navigation and opening tools.
- Validate the real packaged dashboard → Island → calculation flow, plus Lua syntax, before release.
- Secondary labels and success, warning and error text use the shared readable
  foreground colors in both themes. This includes the Island search groups,
  dashboard sidebar, paths, onboarding and tool results.
- Pins Arcade Link and its design kit to v0.4.15 and adds `.editorconfig`.

### Fixed

- Restore the floating Hyprland Island and global shortcut registration by fixing Lua regex quoting.

## [0.4.0] - 2026-10-29

### Added

- New command-line flags: `--show`, `--hide`, `--toggle` and `--status`.

### Changed

- The dashboard is its own window: a normal, resizable window with a sidebar
  (Tools, Jobs, Engines, Pipelines, Plugins, Settings) that you can close
  without quitting Box. The Island stays the quick search overlay, and the
  first-run setup happens inside it.
- Box uses the shared Arcade design kit (Inter, the kit's colours, controls
  and icons) in the Island, the dashboard and the pinned-reference window.
  The tray icon is the monochrome Box glyph.
- Settings follows the shared order: General (start at login, save folder),
  Shortcuts, Clipboard history, Privacy, Connected apps and About (version,
  copy diagnostics, open logs).
- Box moves to the `dev.arcade.Box` identifier and Arcade's shared folders
  (`arcade/box`). The first start moves your data there, checks the copy and
  then removes the old folder. The desktop app and the `arcade-box` command
  line now share one database. On macOS the new bundle id means screen
  recording and accessibility permissions are asked for again.
- The default shortcut on macOS is ⌃⌥Space for new installs; existing users
  keep ⇧⌘Space.
- Releases are now made from a version tag (`tag.yml`, then `release.yml`);
  the assets are unchanged. The repository now includes the GPL-3.0 licence
  text.

### Fixed

- Fixed: the global shortcut stopped working on Wayland after it was saved
  (B1); unit symbols lost their case, so `1 mW to W` gave 1000000 W (B2);
  `in` (inch) was dropped as a connector word (B3); compound amounts such as
  `5 ft 11 in` and energy prefixes were missing (B4); the calculator couldn't
  call `log10` (B5); rounded result text changed the number (B6); Image
  convert and Favicon refused SVG files (B7); Batch barcodes refused CSV
  files (B8); multi-language OCR such as `eng+deu` was rejected (B9).
- Fixed: Image compare refused a PNG with transparency against its JPEG copy,
  and it reported every difference twice as large (up to 510 for 8-bit
  images). Screen tools run from the terminal now say they need the desktop
  app.

## [0.3.5] - 2026-10-19

### Changed

- The Island now takes keyboard focus when you open it with the shortcut on X11
  window managers that prevent focus stealing, such as Openbox. It opened
  without focus, so what you typed went nowhere and Esc did nothing until you
  clicked into it. The shortcut is caught outside GTK, so the Island carried an
  old user time; it is now shown with the X server's current time.

## [0.3.4] - 2026-10-19

### Changed

- The Island and Settings no longer crash Arcade Box when it runs from its
  AppImage (0.3.1 to 0.3.3). Since 0.3.1 Box moved to the folder you started it
  from so relative paths work in `arcade-box`, and the web view behind the
  Island and Settings then could not find its helper programs, which are looked
  up relative to the AppImage. The terminal tools still resolve paths against
  your folder; the desktop app goes back into the AppImage's folder first.
- The AppImage check in CI now opens Settings from the installed AppImage and
  fails if Box quits.

## [0.3.3] - 2026-10-19

### Changed

- A helper an app starts from its own image (such as a settings window) keeps
  working after the app quits: the previous release stopped passing the AppImage
  runtime's keep-alive pipe to every program, its own helpers included, so
  quitting could unmount the image under them. Now only programs from another
  image (the installed copy, other Arcade apps, a restart through the AppImage
  file) drop it, so installing from Downloads still leaves nothing behind.
- Restarting after the Island closes no longer keeps the previous image mounted.

## [0.3.2] - 2026-10-19

### Changed

- Installing or updating from your Downloads folder no longer leaves the
  downloaded AppImage mounted and its runtime running. The previous release
  stopped passing on the handle on the AppImage's mount, but the runtime also
  waits on a pipe the app inherits, and the installed copy still inherited that;
  now no inherited handle is passed on.
- `arcade-box --version` reports the app's version (it said `arcadebox 0.1.0`),
  and its help names the `arcade-box` command.

## [0.3.1] - 2026-10-19

### Changed

- Updating or installing from your Downloads folder, using the Island (Box
  restarts lean afterwards) and starting other Arcade apps no longer leave the
  old AppImage mounted and its runtime (about 20 MB) running. A program the app
  started inherited an open handle on its AppImage mount and kept it busy.
- `arcade-box` in a terminal accepts relative paths (`arcade-box run
  arcade.text.csv --file people.csv`); before, only absolute paths worked.

## [0.3.0] - 2026-10-18

### Changed

- Tools: colour conversion keeps alpha and accepts percentage RGB; CSV keeps its
  headers; big integers stay exact; XLSX export uses the right delimiters.
- Duplicate finder: overlapping folders are scanned once, several folders can be
  checked together, and one hash buffer is reused. Photo tools follow the EXIF
  orientation, and cover images keep their order. The image pipeline peaks at
  about 44 MB instead of 215 MB.
- The site check uses your system's DNS servers.
- Lower idle memory: WebKit's processes are shed after the Island closes;
  reopening takes about a second.
- The shortcut is shown as "Ctrl+Alt+B", Esc closes the first-run card, and logs
  are written to the folder Box advertises, also without a terminal.
- On Linux the `arcade-box` terminal command is installed with the app and removed
  when you uninstall it.
- The install prompt matches the other Arcade apps.
- Built against Arcade Link commit `2fc7c91`.

## [0.2.1] - 2026-10-15

### Changed

- Create the Island's WebView only when UI is needed (shortcut, tray "Open Box", Settings, a second launch, Link `app.activate` or `box.open`) and destroy it when the window is closed, or 15 s after the Island is hidden. A `--background` start no longer runs WebKit/WebView2 processes; it measured about 419 MiB RSS before (arcade-desktop 171 + WebKitWebProcess 184 + WebKitNetworkProcess 64 MiB). The tray, the global shortcut, the Link server and jobs such as `box:arcade.image.ocr` run in Rust without a WebView (SPEC §17.5).
- `box.open` requests that arrive while the Island is loading are delivered once it is ready.
- Closing the last window (the Island or a pinned image) no longer ends the resident process.

## [0.2.0] - 2026-10-14

### Added

- Add Arcade Link v0.3.0 hub methods, tray hosting and portable settings.
- Add receipt-owned installation, repair and removal, with Linux first-run setup and macOS Applications support.
- Add user guides, generated shortcut tables and CI checks with isolated profiles on Rust 1.88.

### Changed

- Use the shared per-user Windows installer integration and release tools from Link v0.3.0.

[Unreleased]: https://github.com/qa-p1/Arcade-box/compare/v1.0.0...HEAD
[1.0.0]: https://github.com/qa-p1/Arcade-box/compare/v0.4.3...v1.0.0
[0.4.3]: https://github.com/qa-p1/Arcade-box/compare/v0.4.2...v0.4.3
[0.4.2]: https://github.com/qa-p1/Arcade-box/compare/v0.4.1...v0.4.2
[0.4.1]: https://github.com/qa-p1/Arcade-box/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/qa-p1/Arcade-box/compare/v0.3.5...v0.4.0
[0.3.5]: https://github.com/qa-p1/Arcade-box/compare/v0.3.4...v0.3.5
[0.3.4]: https://github.com/qa-p1/Arcade-box/compare/v0.3.3...v0.3.4
[0.3.3]: https://github.com/qa-p1/Arcade-box/compare/v0.3.2...v0.3.3
[0.3.2]: https://github.com/qa-p1/Arcade-box/compare/v0.3.1...v0.3.2
[0.3.1]: https://github.com/qa-p1/Arcade-box/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/qa-p1/Arcade-box/compare/v0.2.1...v0.3.0
[0.2.1]: https://github.com/qa-p1/Arcade-box/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/qa-p1/Arcade-box/compare/v0.1.2...v0.2.0
