#!/bin/sh
# Fails when a built lrfl holds the tests' key store, test portal or test clock
# (the cargo feature `test-keys`). Run on every binary that ships: by
# `make smoke`, by CI, and by the release job for each target.
set -eu
bin="$1"
for v in LRFL_TEST_KEYS LRFL_TEST_PORTAL LRFL_TEST_NOW; do
  if grep -aq "$v" "$bin"; then
    echo "error: $bin holds $v: it was built with the feature test-keys" >&2
    exit 1
  fi
done
echo "$bin: no test hooks"
