#!/bin/sh
set -eu
if [ "${OXV0_PROVIDER+x}" != x ] && [ -n "${OX_PROVIDER:-}" ]; then export OXV0_PROVIDER="$OX_PROVIDER"; fi
if [ "${OXV0_MODEL+x}" != x ] && [ -n "${OX_MODEL:-}" ]; then export OXV0_MODEL="$OX_MODEL"; fi
if [ -z "${OX_AUTH_DIR:-}" ] && [ -z "${OX_HOME:-}" ] && [ ! -f "$HOME/.ox/auth/auth.json" ] && [ -f "$HOME/.monolex/runtime/loop/auth.json" ]; then
    export OX_AUTH_DIR="$HOME/.monolex/runtime/loop"
fi

ox_tui_launcher=$0
while [ -L "$ox_tui_launcher" ]; do
    ox_tui_directory=$(CDPATH= cd -- "$(dirname -- "$ox_tui_launcher")" && pwd)
    ox_tui_link=$(readlink "$ox_tui_launcher")
    case "$ox_tui_link" in
        /*) ox_tui_launcher=$ox_tui_link ;;
        *) ox_tui_launcher=$ox_tui_directory/$ox_tui_link ;;
    esac
done
ox_tui_directory=$(CDPATH= cd -- "$(dirname -- "$ox_tui_launcher")" && pwd)
exec "$ox_tui_directory/ox" "$@"
