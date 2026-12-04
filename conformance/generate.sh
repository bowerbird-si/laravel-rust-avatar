#!/usr/bin/env sh
# Regenerates conformance/fixtures from laravolt/avatar 8.0.2 itself.
# Run through `scripts/kit parity regenerate`, which uses the PHP image pinned in parity.toml.
set -eu
export LC_ALL=C.UTF-8
export TZ=UTC
cd "$(dirname "$0")/php"
composer install --no-interaction --no-progress --quiet
php -d precision=14 -d serialize_precision=14 -d date.timezone=UTC generate.php
