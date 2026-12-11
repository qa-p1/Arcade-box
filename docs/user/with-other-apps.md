---
title: Works with other Arcade apps
order: 4
since: 0.2.0
---

# Works with other Arcade apps

Enable **Connect with other Arcade apps** in Box’s Connected apps settings. Each connection can be switched off separately. An action appears only when its peer is installed, enabled, and able to handle the current result.

| App | What Box can do with it |
|---|---|
| Arcade Lens | Box's screen tools (Screenshot, Screen QR, Screen OCR, Screen Color Picker) select the area with Lens, and Pin and Screen Ruler open Lens itself. Ask Lens to recognize or inspect a captured image. Without Lens, Box's own tools run and offer to install it. Box keeps its own screen recorder. |
| Arcade Look | Preview supported files and results in Look instead of opening another app. |
| Arcade Clipboard | Clipboard History opens Clipboard's picker, and Box keeps no history of its own while Clipboard is installed. Send supported text and files to your paired devices. |
| Arcade Shelf | Add result files, folders, or text to Shelf as references. |
| Arcade Wheel | Add Box tools, presets, or flows to Wheel. |
| Arcade Find | Find can call Box tools and flows from its action list. Box does not provide a separate Find action in its own result menu. |

Box also provides tool and pipeline actions to other connected apps. Calls that send data away from this computer, run commands, or use the network can require approval. Inspect the action preview before approving.

Arcade Tools manages Box from its **Apps** tab. When Tools is running it can host the Arcade tray icon; Box uses its own tray icon otherwise.

Actions depend on the peers’ versions and platform support. See [Arcade Link](https://github.com/qa-p1/Arcade-box/blob/main/docs/dev/link.md) for the current action list and behavior.
