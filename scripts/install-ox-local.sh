#!/usr/bin/env bash
set -euo pipefail
osox_recipe="${1:-${OSOX_RELEASE_RECIPE:-}}"
if [ "$#" -gt 1 ] || [ -z "$osox_recipe" ]; then
    printf '%s\n' 'Usage: scripts/install-ox-local.sh <product-build-recipe.json>' >&2
    printf '%s\n' 'The shared owner verifies both products and atomically selects one release. For a preview, build and run an explicit Cargo binary.' >&2
    exit 2
fi
exec monolex-deploy set "$osox_recipe" --run --activate
