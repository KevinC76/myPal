#!/usr/bin/env bash
# next-version.sh LATEST BUMP -> the next version, no "v".  BUMP: x | y | z
#   x  full release         1.4.2 -> 2.0.0
#   y  major feature/change 1.4.2 -> 1.5.0
#   z  fix or minor change  1.4.2 -> 1.4.3   (also any other BUMP)
# `next-version.sh --test` runs the self-check.
set -euo pipefail
next() {
  local v="${1#v}" bump="$2" x y z
  IFS=. read -r x y z <<<"$v"
  [[ "$x.$y.$z" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "not x.y.z: $1" >&2; return 1; }
  case "$bump" in
    x) echo "$((x + 1)).0.0" ;;
    y) echo "$x.$((y + 1)).0" ;;
    *) echo "$x.$y.$((z + 1))" ;;
  esac
}
if [ "${1:-}" = --test ]; then
  fail=0
  check() { [ "$(next "$1" "$2")" = "$3" ] || { echo "FAIL next $1 $2 = $(next "$1" "$2"), want $3"; fail=1; }; }
  check v0.1.1 z 0.1.2; check v0.1.1 y 0.2.0; check v0.1.1 x 1.0.0
  check 1.4.9 z 1.4.10; check 1.4.9 y 1.5.0; check v1.4.9 x 2.0.0; check v1.4.9 "" 1.4.10
  next v1.x z 2>/dev/null && { echo "FAIL accepted a bad version"; fail=1; }
  [ $fail = 0 ] && echo "next-version: ok"; exit $fail
fi
next "$@"
