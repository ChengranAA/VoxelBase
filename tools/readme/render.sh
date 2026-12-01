#!/bin/sh
# Render the README pictures (tools/readme/pictures.html) to docs/readme/*.png
# with headless Chrome, and the dot-matrix SVGs with dots.py.
set -e
here=$(cd "$(dirname "$0")" && pwd)
out="$here/../../docs/readme"
chrome=${CHROME:-"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"}
mkdir -p "$out"
python3 "$here/dots.py"
for spec in hero:1600x1000 mosaic:1600x1000 together:1600x780; do
    name=${spec%%:*}; size=${spec#*:}
    "$chrome" --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=2 \
        --allow-file-access-from-files --virtual-time-budget=3000 \
        --window-size="${size%x*},${size#*x}" --screenshot="$out/$name.png" \
        "file://$here/pictures.html?p=$name" 2>/dev/null
    echo "$out/$name.png"
done
