# Tunnel and light, 0.4

Master: logo.svg. Render platform assets using python3 scripts/build-brand.py
(librsvg + installed Tauri CLI). Slate arches, graphite backing, warm exit light.
The exit is dim when stopped, softly pulses while connecting and stays on with SSH.
It does not indicate application capture or DNS leak protection.

The visual concept was generated with the built-in image_gen tool, then redrawn
as deterministic SVG. Prompt: minimal rounded-square app icon, three receding
tunnel arches, graphite/slate-blue, warm ivory light, legible at 24px, no text,
no green/teal, no shields/padlocks, restrained gradients.

Client accent choices: blue, graphite, warm. These are local presentation choices;
network settings and server credentials remain unchanged. Launcher icons are static;
connection-state animation lives inside the app and in the desktop tray.
