#!/bin/sh
# Renders the UI on a virtual X server and saves it as a PNG.
#   crates/ui/tools/screenshot.sh [out.png] [light|dark] [page]
# The page is launcher (all businesses) or a page id of the open book's workspace (home,
# customers, documents, receipts, deposits, donations, expenses, sales, reports, settings, import,
# bank, ledger, backup).
# kit is the gallery of components in their states; AUDEN_SIZE=1024x2400 shows all of it.
# AUDEN_DEMO=1 fills it with sample data; AUDEN_DB and AUDEN_BOOK show real files.
# AUDEN_SIZE=<w>x<h> sizes screen and window; AUDEN_DIALOG=add|invalid opens the add dialog,
# detail the first customer card or, on documents, the newest tax invoice.
# On the launcher menu|edit|delete opens the first row's menu, edit dialog or deletion question,
# and filter|nomatch types a search that keeps one business or none.
# On documents new|new-filled|new-issued opens the invoice form, fills it, and saves it.
# On receipts new|new-filled|new-saved does the same with the receipt form, and with AUDEN_DEMO=1
# donation|donation-saved|donation-expired fills a donation, saves it, or is refused.
# On journal new|new-filled|new-saved opens the entry form, fills it, and posts it; reverse opens
# the storno dialog of a final entry, and bulk marks the drafts.
# On expenses new|new-filled|new-saved opens the invoice form, fills it, and saves it.
# On ledger empty|account|drafts|account-export picks an account with no movements, the bank
# account, one a draft touches, or writes the bank account's CSV file.
# On deposits, with AUDEN_DEMO=1, new|new-marked|new-saved|cheques|due|list|cancel shows the
# cheques that wait, two marked, a stored deposit, the cheques, a due date correction, the deposits
# and the cancellation question; setup shows the accounts form.
# On reports trial-balance|pnl|vat|aging picks the report; with an -export suffix its CSV file is
# written to AUDEN_EXPORT_DIR.
# On card-match, with AUDEN_DEMO=1, empty|difference|balanced|matched|report shows that state
# of a card.
# On bank, with AUDEN_DEMO=1, empty|statement|reconciled|report shows an account with no
# statement, with open rows, fully matched, or the reconciliation report; match|entry|undo opens
# that panel of a row.
# There ai-preview|ai-running|ai-proposals|ai-none|ai-failed|ai-saved shows the search for matches:
# what would leave, a run, its proposals, none left, no connection and the strip of an automatic
# save. On settings ai-empty|ai-key-saved|ai-refused shows the assistant's settings. All need
# AUDEN_DEMO=1, answer from a script and touch neither the network nor the user's key folder.
# On donations, with AUDEN_DEMO=1, sample issues a few donations; sample-export writes the CSV.
# On backup, with AUDEN_DEMO=1, empty|list|damaged|failed shows the page with no backups, a few,
# an unreadable one or a failed run, summary|replace the restore of a backup, and
# closing|close-ask|close-failed the question of a closing
# window. On home backup-old shows the strip of an old backup, and copy the strip of a window
# opened for checking. On the launcher new-computer shows an empty registry, and
# restore|restore-folder|restored the restore dialog over it.
# On sales month|customer|item picks the view, with the same -export suffix.
# On settings changed|saved types a new VAT rate (and saves it), invalid saves refused values and
# month opens the fiscal month list; with AUDEN_DEMO=1 donation saves a public institution.
# On import table|folder reads the demo's sample file or export folder; mapping|validation|result
# go on with the table of cards, journal-validation|journal-result with the sample journal.
# With AUDEN_DEMO=1 bank-preview|bank-duplicates|bank-refusal shows a bank statement file.
# help opens the shortcuts sheet, on any page.
# The theme also comes from AUDEN_THEME; the direction from AUDEN_DIR=rtl|ltr.
# Without system dev packages the sysroot in GPUI_SYSROOT is used, by default
# ~/.cache/gpui-sysroot (docs/gpui-feasibility.md).
set -eu

size=${AUDEN_SIZE:-1024x700}
: "${GPUI_SYSROOT=$HOME/.cache/gpui-sysroot}"

if [ -d "$GPUI_SYSROOT" ]; then
    lib=$GPUI_SYSROOT/usr/lib/x86_64-linux-gnu
    export PATH="$GPUI_SYSROOT/usr/bin:$PATH"
    export LD_LIBRARY_PATH="$lib"
    export PKG_CONFIG_SYSROOT_DIR="$GPUI_SYSROOT"
    export PKG_CONFIG_LIBDIR="$lib/pkgconfig:$GPUI_SYSROOT/usr/share/pkgconfig"
    export RUSTFLAGS="-L native=$lib"
fi

# Second stage, inside xvfb-run.
if [ "${1:-}" = --capture ]; then
    out=$2
    # The app is killed, so its temporary demo files are removed from here.
    tmp=$(mktemp -d)
    log=$tmp/log
    TMPDIR=$tmp "$3" >"$log" 2>&1 &
    app=$!
    trap 'kill "$app" 2>/dev/null || true; rm -rf "$tmp"' EXIT
    sleep "${SHOT_DELAY:-6}"
    if ! kill -0 "$app" 2>/dev/null; then
        echo "the app exited before the capture:" >&2
        cat "$log" >&2
        exit 1
    fi
    ffmpeg -loglevel error -y -f x11grab -draw_mouse 0 -video_size "$size" \
        -i "$DISPLAY" -frames:v 1 -update 1 "$out"
    exit 0
fi

export AUDEN_THEME="${2:-${AUDEN_THEME:-light}}"
export AUDEN_PAGE="${3:-${AUDEN_PAGE:-launcher}}"
out=${1:-target/ui-$AUDEN_PAGE-$AUDEN_THEME.png}
root=$(cd "$(dirname "$0")/../../.." && pwd)
self=$root/crates/ui/tools/screenshot.sh
case $out in /*) ;; *) out=$PWD/$out ;; esac
cd "$root"
cargo build -q -p auden-ui
mkdir -p "$(dirname "$out")"
env -u WAYLAND_DISPLAY xvfb-run -a -s "-screen 0 ${size}x24" \
    "$self" --capture "$out" "${CARGO_TARGET_DIR:-$root/target}/debug/auden-ui"
echo "$out"
