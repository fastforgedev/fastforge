#!/bin/sh
set -e

BINARY_NAME="fastforge"
INSTALL_DIR="${FASTFORGE_INSTALL_DIR:-${HOME}/.local/bin}"
BINARY_PATH="${INSTALL_DIR}/${BINARY_NAME}"

# ── Terminal colors ────────────────────────────────────────────────────────────
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
CYAN='\033[0;36m'
BOLD='\033[1m'
RESET='\033[0m'

info()    { printf "${CYAN}info${RESET}  %s\n" "$1"; }
success() { printf "${GREEN}✓${RESET}     %s\n" "$1"; }
warn()    { printf "${YELLOW}warn${RESET}  %s\n" "$1"; }
error()   { printf "${RED}error${RESET} %s\n" "$1" >&2; exit 1; }

# ── Main ──────────────────────────────────────────────────────────────────────
main() {
  printf "\n${BOLD}fastforge uninstaller${RESET}\n\n"

  if [ ! -e "$BINARY_PATH" ] && [ ! -L "$BINARY_PATH" ]; then
    # Fall back to the legacy default location (/usr/local/bin) when no custom
    # FASTFORGE_INSTALL_DIR was specified.
    if [ -z "$FASTFORGE_INSTALL_DIR" ] && { [ -e "/usr/local/bin/${BINARY_NAME}" ] || [ -L "/usr/local/bin/${BINARY_NAME}" ]; }; then
      INSTALL_DIR="/usr/local/bin"
      BINARY_PATH="/usr/local/bin/${BINARY_NAME}"
    else
      warn "${BINARY_NAME} not found at ${BINARY_PATH}. Nothing to uninstall."
      exit 0
    fi
  fi

  INSTALLED_VERSION="$("$BINARY_PATH" --version 2>/dev/null || true)"
  info "Found: ${INSTALLED_VERSION:-${BINARY_NAME}} at ${BINARY_PATH}"

  # Unlinking a file requires write permission on its parent directory, not the
  # file itself (e.g. a user-owned binary moved into root-owned /usr/local/bin).
  if [ -w "$INSTALL_DIR" ]; then
    rm -f "$BINARY_PATH"
  else
    info "Requesting elevated permissions to remove ${BINARY_PATH}..."
    sudo rm -f "$BINARY_PATH"
  fi

  success "Removed ${BINARY_PATH}"

  REMAINING_PATH="$(command -v "$BINARY_NAME" 2>/dev/null || true)"
  if [ -n "$REMAINING_PATH" ]; then
    warn "Another '${BINARY_NAME}' still exists on your PATH at ${REMAINING_PATH}."
  fi

  printf "\n${BOLD}${GREEN}fastforge uninstalled successfully.${RESET}\n\n"
}

main
