#!/usr/bin/env bash
# Regenerates the SLOW5/BLOW5 test fixtures in this directory.
#
# Requires uv (Python 3.11 for blue-crab) and slow5tools 1.5.0 on PATH or in
# $SLOW5TOOLS. Writes only into this directory.
#
#   1. source-0.pod5 and source-1.pod5: small POD5s with realistic metadata,
#      one run each (generate_source.py).
#   2. blue-crab p2s converts each to BLOW5, as users do, and slow5tools merge
#      joins them into one file with two read groups.
#   3. slow5tools view writes every compression combination and SLOW5 ASCII,
#      and slow5tools index writes a .idx for each file.
#   4. expected.json records per-read values from the POD5 for the tests.
set -euo pipefail

cd "$(dirname "$0")"
slow5tools=${SLOW5TOOLS:-slow5tools}
python=(uv run --quiet --python 3.11 --with pod5==0.3.36 --with numpy python)

rm -f source-0.pod5 source-1.pod5 source-0.blow5 source-1.blow5 base.blow5 \
    ./*.blow5 ./*.slow5 ./*.idx expected.json SHA256SUMS
"${python[@]}" generate_source.py source expected.json
for k in 0 1; do
    uv run --quiet --python 3.11 --with blue-crab blue-crab p2s "source-$k.pod5" -o "source-$k.blow5"
done
"$slow5tools" merge source-0.blow5 source-1.blow5 -o base.blow5
rm -f source-0.blow5 source-1.blow5

for rec in none zlib zstd; do
    for sig in none svb-zd ex-zd; do
        "$slow5tools" view base.blow5 -c "$rec" -s "$sig" -o "${rec}-${sig}.blow5"
    done
done
"$slow5tools" view base.blow5 -o reads.slow5
rm -f base.blow5
for f in ./*.blow5 ./*.slow5; do
    "$slow5tools" index "$f"
done
sha256sum ./*.blow5 ./*.slow5 ./*.idx source-0.pod5 source-1.pod5 expected.json > SHA256SUMS
