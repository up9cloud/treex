#!/usr/bin/env bash
# Puts the checkers tool/gate.mjs runs into .tools/, pinned by checksum.
set -euo pipefail
cd "$(dirname "$0")/.."

case "$(uname -s)-$(uname -m)" in
Linux-x86_64)
	rust=x86_64-unknown-linux-musl gitleaks=linux_x64 actionlint=linux_amd64
	sums="551f6fc83ea457d62a0d98237cbad105af8d557003051f41f3e7ca7b3f2470eb gitleaks
8aca8db96f1b94770f1b0d72b6dddcb1ebb8123cb3712530b08cc387b349a3d8 actionlint
785d381985140ffa172246d82089adeb7f2eb9c774d961c48f77a4494023afb5 cargo-machete
f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c cargo-deny"
	;;
Darwin-arm64)
	rust=aarch64-apple-darwin gitleaks=darwin_arm64 actionlint=darwin_arm64
	sums="b40ab0ae55c505963e365f271a8d3846efbc170aa17f2607f13df610a9aeb6a5 gitleaks
aba9ced2dee8d27fecca3dc7feb1a7f9a52caefa1eb46f3271ea66b6e0e6953f actionlint
0659860970e26179d730d1a2e99fc6513e41fea122ad5451d7ae43234fc1ebab cargo-machete
be9bf38764d7b87998a27cd1897e507161bd6ac18fca12609cb292b6853ba4c9 cargo-deny"
	;;
*)
	echo "no pinned checkers for $(uname -sm); CI runs them on Linux" >&2
	exit 1
	;;
esac

sha256() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p .tools

fetch() { # <name> <url>
	local want
	want=$(awk -v n="$1" '$2 == n { print $1 }' <<<"$sums")
	mkdir "$tmp/$1"
	curl -fsSL --retry 3 -o "$tmp/$1.tar.gz" "https://github.com/$2"
	if [ "$(sha256 "$tmp/$1.tar.gz")" != "$want" ]; then
		echo "$1: checksum mismatch" >&2
		exit 1
	fi
	tar xzf "$tmp/$1.tar.gz" -C "$tmp/$1"
	find "$tmp/$1" -type f -name "$1" -exec install -m 755 {} ".tools/$1" \;
}

fetch gitleaks "gitleaks/gitleaks/releases/download/v8.30.1/gitleaks_8.30.1_$gitleaks.tar.gz"
fetch actionlint "rhysd/actionlint/releases/download/v1.7.12/actionlint_1.7.12_$actionlint.tar.gz"
fetch cargo-machete "bnjbvr/cargo-machete/releases/download/v0.10.1/cargo-machete-v0.10.1-$rust.tar.gz"
fetch cargo-deny "EmbarkStudios/cargo-deny/releases/download/0.22.3/cargo-deny-0.22.3-$rust.tar.gz"
npm install --prefix .tools --no-save --no-audit --no-fund --silent jscpd@5.4.4 oxlint@1.99.0
echo "checkers are in .tools/"
