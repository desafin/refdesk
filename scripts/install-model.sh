#!/usr/bin/env bash
# Opens refdesk's dialog that downloads the translation model (refdesk --install-model).
#
# The model's address, size and checksum live in refdesk itself (docs/ARCHITECTURE.md §4.19);
# this only finds the refdesk next to it and runs it: bin/refdesk in an unpacked release folder,
# or refdesk in the same folder (the .deb installs this as /usr/bin/refdesk-install-model next
# to /usr/bin/refdesk), else refdesk on PATH. When refdesk is already running, its window shows
# the dialog.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

find_refdesk() {
    local candidate
    for candidate in "$here/bin/refdesk" "$here/refdesk"; do
        if [ -x "$candidate" ] && [ ! -d "$candidate" ]; then
            printf '%s\n' "$candidate"
            return 0
        fi
    done
    command -v refdesk 2>/dev/null
}

if [ "${1:-}" = --help ] || [ "${1:-}" = -h ]; then
    echo "Opens refdesk's dialog that downloads the translation model (about 2.5 GB)."
    echo "Usage: $(basename "$0")"
    if refdesk="$(find_refdesk)"; then
        echo "Runs: $refdesk --install-model"
    else
        echo "refdesk was not found next to this script or on PATH."
    fi
    exit 0
fi
if [ "$#" -ne 0 ]; then
    echo "$(basename "$0"): unknown argument: $1" >&2
    exit 2
fi
if ! refdesk="$(find_refdesk)"; then
    echo "$(basename "$0"): refdesk was not found next to this script or on PATH" >&2
    exit 1
fi
exec "$refdesk" --install-model
