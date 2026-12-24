#!/usr/bin/env bash
# Bazel's workspace status command (`.bazelrc`). Only stamped targets read its output, under
# `--stamp`, which the image builds pass. Only `STABLE_` keys: a volatile key changes on every build.
set -euo pipefail

echo "STABLE_ACCESS_VERSION ${ACCESS_VERSION:-dev}"
echo "STABLE_DEPOSIT_VERSION ${DEPOSIT_VERSION:-dev}"
