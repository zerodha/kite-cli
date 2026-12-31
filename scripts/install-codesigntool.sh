#!/usr/bin/env bash
# Installs SSL.com's CodeSignTool, which signs through their eSigner service. Needs Java.
set -euo pipefail

version=v1.3.2
checksum=f14b1e1ef14bfa1fd00279c363aab0debbf5dcfba0e4bcdce5d22bb771de0e3a
destination=${1:?usage: install-codesigntool.sh DESTINATION}

scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
curl --proto '=https' --tlsv1.2 --fail --location --silent --show-error \
    "https://github.com/SSLcom/CodeSignTool/releases/download/$version/CodeSignTool-$version.zip" \
    -o "$scratch/tool.zip"
echo "$checksum  $scratch/tool.zip" | sha256sum --check
mkdir -p "$destination"
unzip -q "$scratch/tool.zip" 'jar/*' 'conf/*' -d "$destination"
mkdir -p "$destination/logs"
