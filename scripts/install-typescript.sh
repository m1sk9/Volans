#!/bin/sh
set -eu

if [ $# -ne 1 ]; then
  echo "usage: $0 <new folder>" >&2
  exit 2
fi

case "$(uname -s)" in
  Darwin) os=macos ;;
  Linux) os=linux ;;
  *) echo "mise.toml has no TypeScript for $(uname -s)" >&2; exit 1 ;;
esac
case "$(uname -m)" in
  arm64 | aarch64) arch=arm64 ;;
  x86_64) arch=x64 ;;
  *) echo "mise.toml has no TypeScript for $(uname -m)" >&2; exit 1 ;;
esac

section=$(sed -n "/\"http:typescript\"\.platforms\.$os-$arch\]/,/^\$/p" "$(dirname "$0")/../mise.toml")
url=$(printf '%s\n' "$section" | sed -n 's/^url = "\(.*\)"$/\1/p')
checksum=$(printf '%s\n' "$section" | sed -n 's/^checksum = "sha256:\(.*\)"$/\1/p')

mkdir "$1"
archive="$1/typescript.tgz"
curl -fsSL --retry 3 -o "$archive" "$url"
# Not sha256sum, which older versions of macOS lack.
echo "$checksum  $archive" | shasum -a 256 -c -
tar -xzf "$archive" -C "$1" --strip-components=1
rm "$archive"
