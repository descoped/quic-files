#!/bin/sh
# Put quicfilesd and cloudflared inside the app.
#
# The app starts the daemon it carries when none is running, and the daemon opens its tunnels with the
# cloudflared beside it, so the app needs nothing installed. Xcode runs this after it has compiled the app
# and before it signs the bundle, so both are sealed into the app's signature.
#
# cloudflared comes from Homebrew on the building Mac (`brew install cloudflared`), and is signed again here
# with the app's identity and the hardened runtime, which notarisation requires. Its licence (Apache 2.0)
# goes into Contents/Resources.
#
# Writes: <app>/Contents/Helpers/quicfilesd, <app>/Contents/Helpers/cloudflared,
#         <app>/Contents/Resources/cloudflared-LICENSE
set -eu

app=$(cd "$(dirname "$0")/.." && pwd)
root=$(cd "$app/.." && pwd)

# Xcode runs scripts with a minimal PATH that has neither rustup nor Homebrew.
PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/opt/homebrew/opt/rustup/bin:/usr/local/bin:$PATH"
export PATH
if ! command -v cargo >/dev/null 2>&1; then
  echo "error: cargo not found. Install Rust from https://rustup.rs and build again." >&2
  exit 1
fi
cloudflared=$(command -v cloudflared || true)
if [ -z "$cloudflared" ]; then
  echo "error: cloudflared not found. Install it with 'brew install cloudflared' and build again." >&2
  exit 1
fi
# Homebrew links bin/cloudflared to its keg, where the licence lies beside bin/.
cloudflared=$(realpath "$cloudflared")
licence=$(dirname "$(dirname "$cloudflared")")/LICENSE

cd "$root"
cargo build --quiet --release -p quicfilesd

target=${CARGO_TARGET_DIR:-$root/target}
helpers="$TARGET_BUILD_DIR/$CONTENTS_FOLDER_PATH/Helpers"
resources="$TARGET_BUILD_DIR/$UNLOCALIZED_RESOURCES_FOLDER_PATH"
mkdir -p "$helpers" "$resources"
cp "$target/release/quicfilesd" "$helpers/quicfilesd"
cp "$cloudflared" "$helpers/cloudflared"
chmod u+w "$helpers/cloudflared"
if [ -f "$licence" ]; then
  cp "$licence" "$resources/cloudflared-LICENSE"
else
  echo "warning: cloudflared's licence was not found next to it; add it to Contents/Resources by hand." >&2
fi

# A program inside a signed app needs a signature of its own, with the hardened runtime so that the app can
# be notarised. Without a signing identity it gets an ad-hoc one.
identity=${EXPANDED_CODE_SIGN_IDENTITY:-}
[ -n "$identity" ] || identity=-
timestamp=--timestamp=none
if [ "${CONFIGURATION:-}" = Release ] && [ "$identity" != - ]; then
  timestamp=--timestamp
fi
codesign --force --sign "$identity" --options runtime "$timestamp" \
  --identifier io.descoped.quicfiles.daemon "$helpers/quicfilesd"
codesign --force --sign "$identity" --options runtime "$timestamp" \
  --identifier io.descoped.quicfiles.cloudflared "$helpers/cloudflared"
