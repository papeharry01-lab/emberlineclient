# Emberline

A small Spotify player written in Rust (librespot + egui). Needs Spotify Premium.

Unofficial: not approved by Spotify. It may stop working, and your account could be at risk.

## Get the .exe and .dmg
1. Make a new GitHub repository and upload everything in this folder, including `.github`.
2. Open the Actions tab and wait for "build" to finish.
3. Download Emberline-windows and Emberline-mac from the bottom of that run.

The app is not code-signed. Windows: More info, then Run anyway.
Mac: try to open it once, then System Settings > Privacy & Security > Open Anyway.

## Run from source
`cargo run --release` (add `-- --demo` to see the layout without signing in).
On Linux install `libasound2-dev` first.

## Sign-in
Spotify's own page opens in your browser. A reusable login is then saved in
`credentials.json` in your local data folder, under `Emberline`. It is not encrypted,
so do not share that file. Delete it to sign out.

## Keeping it light
- Background is drawn at 1/16 of the pixels and stretched.
- 30 fps while focused, 15 in the background, none when paused or minimised.
- 300 px cover art, no embedded browser, no audio cache.
