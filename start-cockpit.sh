#!/usr/bin/env bash
set -euo pipefail

# Ollama HUD cross-platform launcher (macOS / Linux).
# Prefers the native Rust binary; compiles it automatically if cargo is available.
DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$DIR"

run_bin() {
  local bin="$1"
  shift
  case "${1:-}" in
    tui|bench|replay-info|serve|--help|-h|--version|-V)
      exec "$bin" "$@"
      ;;
    *)
      exec "$bin" --open --lan "$@"
      ;;
  esac
}

if [[ -x "$DIR/ollama-hud" ]]; then
  run_bin "$DIR/ollama-hud" "$@"
elif [[ -x "$DIR/target/release/ollama-hud" ]]; then
  run_bin "$DIR/target/release/ollama-hud" "$@"
elif command -v ollama-hud >/dev/null 2>&1; then
  run_bin "$(command -v ollama-hud)" "$@"
elif command -v cargo >/dev/null 2>&1; then
  echo "[Ollama HUD] Building native Rust engine (first run only)..."
  cargo build --release
  run_bin "$DIR/target/release/ollama-hud" "$@"
else
  echo "ollama-hud binary not found and Rust (cargo) is not installed."
  echo "  Option 1: Download a prebuilt binary from GitHub Releases"
  echo "  Option 2: Install Rust via https://rustup.rs and re-run ./start-cockpit.sh"
  exit 1
fi
