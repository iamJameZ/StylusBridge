# Excalidraw RS

![Excalidraw RS for Windows, Linux and macOS: hand-drawn like diagrams, a native Rust app, works offline, AI apps can draw too, free and open source](docs/banner.png)

[Excalidraw](https://github.com/excalidraw/excalidraw)'s editor as a native app for Windows, Linux and macOS, written in Rust.
No browser inside. It opens and saves regular `.excalidraw` files.

This is an independent project, not made or endorsed by the Excalidraw team.

[![Support me on Ko-fi](https://ko-fi.com/img/githubbutton_sm.svg)](https://ko-fi.com/venom21)

## Download

From the [latest release](https://github.com/Venom-a/excalidraw-rs/releases/latest):

| System | File | |
| --- | --- | --- |
| Windows 10 and 11 | `-setup.exe` | Installer, needs no administrator |
| Windows 10 and 11 | `-portable.zip` | Extract it and start `excalidraw-rs.exe` |
| Linux | `-x86_64.AppImage` | Allow it to run as a program, and double-click it |
| Mac with Apple Silicon (beta) | `-macos-arm64.dmg` | Open it, and drag the app to Applications |
| Mac with Intel (beta) | `-macos-x86_64.dmg` | The same |

The Windows and Linux files are for 64-bit PCs. The Windows files aren't signed, so Windows may warn about an unknown publisher the first time.
Linux needs to be about as new as Ubuntu 22.04 or Debian 12, with FUSE.

The app tells you when there's a newer version, and installs it when you say so.

The Mac version is new and needs macOS 11 or later. It isn't signed with Apple, so it won't open the first time: try once, then
go to System Settings > Privacy & Security and click **Open Anyway**.

## What it does

- Excalidraw's drawing tools and hand-drawn look, with tabs, dark mode and 30 languages
- A home page to start a drawing, open a file, or go on with a recent one
- Snapping to other shapes, zen mode, view mode and a minimap, in the Edit menu and with a right click on the canvas
- **Fonts**: Excalidraw's own and all those on your computer, with a search and favourites
- **Right-to-left texts**, such as Arabic and Hebrew, with buttons for the direction
- **Library**: keep shapes and images to use again, and add any of the 230 public libraries of icons and diagram parts without leaving the app
- **Presentations**: each frame is a slide. Put them in order in the slides panel, and press F5 to show them full screen, by hand or by themselves
- **PDF and PowerPoint**: a page for each frame. PowerPoint gets shapes and texts you can edit, or images
- **Charts**: type numbers in a table, or paste cells from Excel or Google Sheets, for a bar, line or radar chart
- **Command palette**: Ctrl+/ finds anything the app does
- **Text to diagram**: describe a diagram and an AI service of your choice draws it. It needs your own API key, or a model
  on your computer such as Ollama
- **Mermaid to Excalidraw**: turns Mermaid into shapes you can edit, without AI
- **Drawing with AI apps**: Claude, Cursor, VS Code and others can draw, add images, put slides in order and export in the open window. Connect them in Preferences > AI

Press `?` in the app for the shortcuts, and Ctrl+, for the preferences.

## Differences from the web app

- No live collaboration or shareable links
- Web embeds only show the page's address
- Emoji are drawn in one colour
- Some shortcuts differ. All tool, view and editor shortcuts can be changed

## Build it

With [Rust](https://rustup.rs) installed:

    cargo build --release

`installer\build.ps1` makes the Windows downloads, and `linux\build.ps1` the AppImage, in Docker. `cargo test` runs the tests.

On a Mac, `macos/build.sh` makes `target/dist/Excalidraw RS.app`, and a `.dmg` of it. The window is drawn by
the GPU with Metal. Shortcuts have Cmd in the place of Ctrl, and Option in the place of Alt.

## License

[MIT](LICENSE), like Excalidraw, which much of this is ported from. Licences of the fonts and libraries are in `licenses`.
