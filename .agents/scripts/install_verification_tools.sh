#!/usr/bin/env bash
set -euo pipefail

case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*)
    echo "Error: Local Linux 7-pillar tool installation (Kani, cargo-fuzz, cargo-mutants, Quint) is unsupported on native Windows. Those pillars execute automatically in CI (ubuntu-latest)." >&2
    exit 1
    ;;
esac

QUINT_VERSION="0.35.0"
CARGO_DENY_VERSION="0.22.3"

install_cargo_tool() {
  local bin="$1"
  local crate="$2"
  local version="${3:-}"
  if command -v "$bin" >/dev/null 2>&1; then
    echo "[ok] $bin already installed ($(command -v "$bin"))"
    return 0
  fi
  if [[ -n "$version" ]]; then
    echo "[install] $crate@$version"
    cargo install --locked "$crate" --version "$version"
  else
    echo "[install] $crate"
    cargo install --locked "$crate"
  fi
}

if rustup toolchain list | grep -q '^nightly'; then
  echo "[ok] rustup nightly toolchain already installed"
else
  echo "[install] rustup toolchain nightly (minimal)"
  rustup toolchain install nightly --profile minimal
fi

install_cargo_tool "cargo-deny" "cargo-deny" "$CARGO_DENY_VERSION"
install_cargo_tool "cargo-fuzz" "cargo-fuzz"
install_cargo_tool "cargo-mutants" "cargo-mutants"
install_cargo_tool "cargo-nextest" "cargo-nextest"
install_cargo_tool "cargo-kani" "kani-verifier"

if [[ ! -d "$HOME/.kani" ]]; then
  echo "[setup] cargo kani setup"
  cargo kani setup
else
  echo "[ok] cargo kani already set up ($HOME/.kani)"
fi

if command -v quint >/dev/null 2>&1; then
  echo "[ok] quint already installed ($(command -v quint))"
elif [[ -x "$HOME/.local/bin/quint" ]]; then
  echo "[ok] quint installed at $HOME/.local/bin/quint (ensure \$HOME/.local/bin is in PATH)"
elif command -v npm >/dev/null 2>&1; then
  NPM_PREFIX="$(npm prefix -g 2>/dev/null || echo /usr/local)"
  if [[ -w "$NPM_PREFIX" || -w "$NPM_PREFIX/lib" ]]; then
    echo "[install] @informalsystems/quint@$QUINT_VERSION (global)"
    npm install -g "@informalsystems/quint@$QUINT_VERSION"
  else
    echo "[install] @informalsystems/quint@$QUINT_VERSION (user prefix: $HOME/.local)"
    mkdir -p "$HOME/.local"
    npm install -g --prefix "$HOME/.local" "@informalsystems/quint@$QUINT_VERSION"
  fi
else
  echo "[warn] npm not found; install Node.js/npm and run: npm install -g @informalsystems/quint@$QUINT_VERSION" >&2
fi

echo ""
echo "=== VERIFICATION TOOLCHAIN STATUS ==="
for tool in cargo-deny quint cargo-kani cargo-fuzz cargo-mutants cargo-nextest; do
  if command -v "$tool" >/dev/null 2>&1; then
    printf "  %-15s %s\n" "$tool" "$(command -v "$tool")"
  elif [[ "$tool" == "quint" && -x "$HOME/.local/bin/quint" ]]; then
    printf "  %-15s %s\n" "$tool" "$HOME/.local/bin/quint"
  else
    printf "  %-15s MISSING\n" "$tool"
  fi
done
