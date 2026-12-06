#!/bin/sh
# Builds dist/TinyVox.app for Apple Silicon: release binary, Info.plist, icon, voice detector.
# No Intel slice: macOS 27 flags apps with Intel code as breaking in macOS 28 (no Rosetta).
set -eu
cd "$(dirname "$0")/.."

export MACOSX_DEPLOYMENT_TARGET=13.0
cargo build --locked --release --target aarch64-apple-darwin

app=dist/TinyVox.app
res=$app/Contents/Resources
mkdir -p "$app/Contents/MacOS" "$res"
cp target/aarch64-apple-darwin/release/tinyvox "$app/Contents/MacOS/tinyvox"
cp assets/Info.plist "$app/Contents/Info.plist"
cp assets/AppIcon.icns "$res/AppIcon.icns"
cp LICENSE "$res/LICENSE"

# Silero VAD (MIT) ships inside the app; speech models are downloaded by the app itself. Fetched once from the
# tinyasr commit vendored in vendor/tinyasr, and checked.
vad=target/silero_vad.onnx
if [ ! -f "$vad" ]; then
	url=https://raw.githubusercontent.com/dkaraush/tinyasr/5144cc9dc6251fc6f451d59f3431e1664ab07fc3/models/silero_vad.onnx.gz
	curl -fsSL "$url" -o "$vad.gz"
	echo "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13  $vad.gz" | shasum -a 256 -c - >/dev/null
	gunzip -f "$vad.gz"
fi
cp "$vad" "$res/silero_vad.onnx"

# Signing. macOS ties Accessibility / microphone grants to the signature, and an ad-hoc one changes on every build,
# so a local self-signed identity is created once in the login keychain (it never leaves this Mac). Builds given to
# other people still need "Open Anyway" on first launch: only an Apple Developer ID avoids that.
identity="TinyVox Local Signing"
if ! security find-certificate -c "$identity" >/dev/null 2>&1; then
	tmp=$(mktemp -d)
	openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj "/CN=$identity" \
		-addext "keyUsage=critical,digitalSignature" -addext "extendedKeyUsage=critical,codeSigning" \
		-keyout "$tmp/key.pem" -out "$tmp/cert.pem" 2>/dev/null
	openssl pkcs12 -export -legacy -inkey "$tmp/key.pem" -in "$tmp/cert.pem" -out "$tmp/id.p12" -passout pass:tinyvox 2>/dev/null \
		|| openssl pkcs12 -export -inkey "$tmp/key.pem" -in "$tmp/cert.pem" -out "$tmp/id.p12" -passout pass:tinyvox
	security import "$tmp/id.p12" -k login.keychain-db -P tinyvox -T /usr/bin/codesign >/dev/null
	rm -rf "$tmp"
fi
codesign --force --sign "$identity" "$app"
echo "$app"
