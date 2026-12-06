#!/bin/sh
# P3-T03 DOCX import checks. The synthetic fixture is built in the Rust tests.
set -eu
cd "$(dirname "$0")/../../.."
cargo test --locked --no-default-features --lib docx::
