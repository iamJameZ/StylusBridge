# Builds the AppImage, target\dist\excalidraw-rs-x86_64.AppImage, and the .zsync file that goes with it. Needs Docker.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
docker build -q -t excalidraw-rs-linux $PSScriptRoot
if ($LASTEXITCODE) { throw 'The build environment failed' }
# what's downloaded and compiled is kept for the next time
docker run --rm --init -v "${root}:/app" -v excalidraw-rs-release:/target -v excalidraw-rs-cargo:/opt/cargo/registry `
    -e EXCALIDRAW_RS_UPDATES excalidraw-rs-linux bash linux/appimage.sh
if ($LASTEXITCODE) { throw 'The build failed' }
