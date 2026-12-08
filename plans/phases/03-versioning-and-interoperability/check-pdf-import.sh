#!/bin/sh
# P3-T04 PDF import checks. The mixed fixture is built by the native Rust test.
set -eu
cd "$(dirname "$0")/../../.."
export OFFISH_REQUIRE_PDF_ISOLATION=1
cargo test --locked --no-default-features --lib pdf:: -- --test-threads=1
