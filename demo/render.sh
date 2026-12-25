#!/usr/bin/env bash
# Run from the repository root with VHS, Python 3 and FFmpeg installed.
set -euo pipefail
cargo build --release --locked
work=$(mktemp -d target/crossoff-demo-XXXXXX)
trap 'rm -rf "$work"' EXIT
frames="$work/frames"
awk -v path="$frames/" '$1 == "Output" { $2 = path } { print }' demo/demo.tape > "$work/demo.tape"
vhs "$work/demo.tape"

# Preserve the original pixels and center the terminal cell grid on a 16:9 canvas.
# Use the text layer without the blinking insertion cursor.
input=(-framerate 30 -i "$frames/frame-text-%05d.png")
canvas='format=rgb24,pad=2560:1440:(ow-iw)/2:(oh-ih)/2:color=0x1d202f'
ffmpeg -v error -y "${input[@]}" -vf "$canvas,scale=out_color_matrix=bt709,format=yuv420p" \
    -c:v libx264 -preset slow -crf 13 -colorspace bt709 -color_primaries bt709 -color_trc bt709 \
    -movflags +faststart demo/demo.mp4

# Build the README preview from the lossless frames, not the compressed video.
preview="fps=15,$canvas,scale=1600:900:flags=lanczos"
ffmpeg -v error -y "${input[@]}" -vf "$preview,palettegen" -frames:v 1 "$frames/palette.png"
ffmpeg -v error -y "${input[@]}" -i "$frames/palette.png" \
    -filter_complex "[0:v]$preview[small];[small][1:v]paletteuse=dither=none:diff_mode=rectangle" \
    -loop 0 demo/demo.gif
