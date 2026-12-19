#!/bin/sh
# Fail if any original game files or extracted assets are tracked.
set -eu
files=$(git ls-files)
if printf '%s\n' "$files" | grep -Ei '(^|/)(DOS4GW\.EXE|SETUP\.[^/]*|analysis/|assets/|ghidra_proj/|data/)|\.(rsc|dig|bob|gif|pal|pcm|rgb|exe|lst|tab|doc|faq|nfo|ico|pif|frm|bat)$'; then
    echo "ERROR: forbidden original game/asset files are tracked" >&2
    exit 1
fi
echo "OK: no original game files or extracted assets tracked"
