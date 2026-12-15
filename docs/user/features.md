---
title: Features
order: 3
since: 0.2.0
---

# Features

Box has 109 catalog tools. Search by the task you want to do; availability depends on your input, platform, permissions, and optional programs. Tools that need local engines do not install them silently.

Search learns what you use. Among tools that match your words equally well, the ones you open and run most often and most lately come first, and a tool you picked for the same words before moves up. With nothing typed, the Island lists your favorites, then **Frequently used**. An exact name always stays on top. What search learned is kept only on this device; **Settings › Privacy › Search learns what you use › Forget** clears it, keeping favorites and history.

## Work with PDFs

- Merge PDFs; split a PDF or extract selected pages; reorder, rotate, or remove pages.
- Compress a PDF, add a signature, fill a PDF form, add a watermark or page numbers, and protect or unlock a PDF.
- Turn images into a PDF, render PDF pages as images, convert a document to PDF, and extract text, images, metadata, or attachments.
- Make a scanned PDF searchable with OCR. This needs Poppler, Tesseract, and qpdf.

Document-to-PDF conversion keeps text, headings, lists, bold text, and tables, but not images or exact page layout. Save older .doc or .ppt files as .docx or .pptx first.

## Edit and convert images

- Convert formats, resize or resample, crop, rotate, flip, compress, and combine images.
- Remove a background, make a passport or ID photo, add a watermark, generate a favicon or app icon, or upscale and enhance an image.
- Blur, pixelate, or redact a region; remove metadata; read text with OCR; extract a color palette; compare two images.
- Box can use libvips or ImageMagick for image work. Some actions need one of these programs.

## Edit and inspect video

- Convert or transcode video, compress toward a target size, trim, crop, resize, rotate, and join clips.
- Extract audio or frames; create a GIF or animated WebP; edit subtitles; make subtitles automatically; inspect media metadata and streams.
- Use the timeline to seek or choose a trim range. Use left/right or up/down arrows to move a handle, Shift with an arrow for a finer step, and Home or End to move to the start or end.
- FFmpeg and ffprobe power many video actions. Subtitle transcription and automatic subtitles use Groq and require **GROQ_API_KEY**.

## Work with audio and speech

Convert, trim, or join audio; normalize loudness; reduce background noise; remove vocals; adjust speed or pitch; trim or split silence; edit audio metadata and cover art; transcribe audio or video; or turn text into speech.

Audio conversion uses FFmpeg. Transcription uses Groq and needs an API key. Text-to-speech uses the operating system’s voice: SAPI on Windows, say on macOS, or eSpeak NG/eSpeak on Linux.

## Download and inspect web content

- Download media, a video transcript or subtitles, a video thumbnail, all images from a page, or a direct file URL.
- Check a website, save a webpage as PDF or a screenshot, extract webpage text, look up WHOIS or domain information, and check your public IP address.
- Media downloads may use yt-dlp. Webpage capture reuses a compatible installed browser. These actions connect to the network and ask for approval where required.

## Transform text and data

Compare or merge text; change case; clean text; convert JSON, YAML, TOML, and XML; edit CSV or TSV; export between Markdown and HTML; check text length and readability; or generate Lorem Ipsum.

Box also includes a calculator; percentage, discount, tax, and tip calculations; loan and EMI estimates; unit, currency, time-zone, and date/time conversion; color conversion and contrast checks; and Excel-to-CSV or CSV-to-Excel conversion.

## Use everyday utilities

Pick a random item from a list, generate a password, use the emoji picker, or run a timer or stopwatch. These are available from the same searchable Island as Box’s file and conversion tools.

## Create and decode codes

Generate or read QR codes and barcodes, including batch barcode labels.

## Use developer utilities

Test regular expressions; convert between number bases and binary encodings; encode, decode, or inspect URL queries; calculate hashes and checksums; generate UUIDs, ULIDs, and other identifiers; inspect JWTs; and build or explain cron expressions.

## Manage files and the desktop

- Batch rename files, find duplicates, compare files or folders, inspect disk and folder sizes, and encrypt or decrypt files.
- Capture a screenshot, record the screen, recognize text from the screen, scan a screen for QR codes or barcodes, sample a screen color, measure screen distances, or pin a frozen screenshot.
- Open clipboard history, paste plain text, pin a window, find or terminate a process, and inspect system information.
- On Linux, Box’s window-pin and paste-plain actions have been exercised on Hyprland. Full Wayland screen selection and recording still need a desktop run.

## Automate work with Flows

Open **Flows** from the dashboard, the tray menu or `arcade-desktop --flows`. A flow is a set of blocks on a canvas joined by wires: drag a block by its title, drag from a dot on its right to a dot on another block to join them, and click a block to change its settings.

- **Start:** choose what starts the flow: by hand, a file added to a folder, a schedule (every few minutes or hours, each day, or each week), new text on the clipboard, or when Box starts. A flow can also start with a file or text you pick.
- **Tools:** any compatible Box tool can be a block, including **Extract from Text** (emails, links, phone numbers, numbers, hashtags or your own pattern), **Fill a Template** and **JSON Query**.
- **Logic:** **If** sends the result down its Yes or No wire.
- **Results:** **Save to a folder**, **Move**, **Rename**, **Add to a file**, **Notify** and **Open** decide what happens to the result. Names and messages can use `{name}`, `{ext}`, `{text}`, `{date}` and `{time}`.

Choose **Test run** to try a flow before you switch it on; each block shows whether it worked, failed or was skipped. Templates give you a ready-made flow to change. Flows that use the network, run commands or send data to other apps ask for approval the first time. Flows saved as pipelines by Box 1.0 open in the canvas unchanged.

## Use plugins

The Plugins page can install community plugins that run in a restricted WebAssembly worker. Review each plugin’s declared permissions before installing it. Plugins are optional; Box’s built-in tools remain available without them.

For tool input formats and detailed limits, see the [tool catalog](https://github.com/qa-p1/Arcade-box/blob/main/docs/tool-catalog.md), [tool matrix](https://github.com/qa-p1/Arcade-box/blob/main/docs/tool-matrix.md), and [provider notes](https://github.com/qa-p1/Arcade-box/blob/main/docs/dev/providers.md).
