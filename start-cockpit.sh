#!/usr/bin/env bash
set -euo pipefail

# Ollama HUD cross-platform launcher (macOS / Linux).
# With no arguments, open a local dashboard. Forward explicit arguments unchanged.
DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if [[ $# -eq 0 ]]; then
  set -- --open
fi

if [[ -x "$DIR/ollama-hud" ]]; then
  exec "$DIR/ollama-hud" "$@"
elif [[ -x "$DIR/target/release/ollama-hud" ]]; then
  exec "$DIR/target/release/ollama-hud" "$@"
elif command -v ollama-hud >/dev/null 2>&1; then
  exec ollama-hud "$@"
elif [[ -f "$DIR/Cargo.toml" ]] && command -v cargo >/dev/null 2>&1; then
  echo "[Ollama HUD] Building native Rust engine (first run only)..."
  exec cargo run --release --locked --manifest-path "$DIR/Cargo.toml" -- "$@"
else
  echo "Ollama HUD needs a release binary or a source checkout with Rust (cargo)." >&2
  echo "  Option 1: Download a prebuilt binary from GitHub Releases" >&2
  echo "  Option 2: Clone the repository and install Rust via https://rustup.rs" >&2
  exit 1
fi
