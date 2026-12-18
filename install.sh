
#!/bin/sh
#
# Figylo installer for macOS.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/code4mk/figylo/main/install.sh | sh
#
# Environment overrides:
#   FIGYLO_VERSION       Release tag (default: latest)
#   FIGYLO_INSTALL_DIR   Destination (default: /Applications)
#
# Legacy compatibility:
#   FIGYTERM_VERSION
#   FIGYTERM_INSTALL_DIR
#

set -eu

REPO="code4mk/figylo"
APP_NAME="Figylo"
BINARY_NAME="figy-term"
LEGACY_APP_NAME="FigyTerm"

INSTALL_DIR="${FIGYLO_INSTALL_DIR:-${FIGYTERM_INSTALL_DIR:-/Applications}}"
REQUESTED_VERSION="${FIGYLO_VERSION:-${FIGYTERM_VERSION:-latest}}"

TMP_DIR=""
MOUNT_POINT=""
SUDO=""

cleanup() {
    if [ -n "$MOUNT_POINT" ] && [ -d "$MOUNT_POINT" ]; then
        hdiutil detach "$MOUNT_POINT" -quiet 2>/dev/null || true
    fi

    if [ -n "$TMP_DIR" ] && [ -d "$TMP_DIR" ]; then
        rm -rf "$TMP_DIR" 2>/dev/null || true
    fi
}

trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

step() {
    printf '\033[1;36m==>\033[0m %s\n' "$1"
}

info() {
    printf '    %s\n' "$1"
}

die() {
    printf '\n\033[1;31mError:\033[0m %s\n' "$1" >&2
    exit 1
}

# ---------------------------------------------------------------------------
# Preflight
# ---------------------------------------------------------------------------

OS="$(uname -s)"

[ "$OS" = "Darwin" ] ||
    die "This installer supports macOS only."

case "$(uname -m)" in
    arm64)
        ARCH_SUFFIX="aarch64"
        ARCH_LABEL="Apple Silicon"
        ;;
    x86_64)
        ARCH_SUFFIX="x64"
        ARCH_LABEL="Intel"
        ;;
    *)
        die "Unsupported architecture: $(uname -m)"
        ;;
esac

command -v curl >/dev/null 2>&1 ||
    die "curl is required but was not found."

command -v hdiutil >/dev/null 2>&1 ||
    die "hdiutil is required but was not found."

command -v pgrep >/dev/null 2>&1 ||
    die "pgrep is required but was not found."

# ---------------------------------------------------------------------------
# Resolve installation privileges
# ---------------------------------------------------------------------------

if [ -d "$INSTALL_DIR" ] && [ -w "$INSTALL_DIR" ]; then
    SUDO=""
else
    command -v sudo >/dev/null 2>&1 ||
        die "sudo is required to install into $INSTALL_DIR."

    SUDO="sudo"

    info "$INSTALL_DIR requires administrator access."
fi

# ---------------------------------------------------------------------------
# Running app check
# ---------------------------------------------------------------------------

if pgrep -x "$BINARY_NAME" >/dev/null 2>&1 ||
   pgrep -x "$APP_NAME" >/dev/null 2>&1 ||
   pgrep -x "$LEGACY_APP_NAME" >/dev/null 2>&1; then
    die "$APP_NAME is running. Quit it before upgrading."
fi

# ---------------------------------------------------------------------------
# Resolve release version without GitHub API
# ---------------------------------------------------------------------------

if [ "$REQUESTED_VERSION" = "latest" ]; then
  step "Finding the latest release"
  # Resolved from the redirect rather than api.github.com: the API allows 60
  # unauthenticated requests an hour per IP, which a shared office address or a
  # CI runner exhausts between two installs. The web host has no such limit.
  LATEST_URL=$(
    curl -fsSLI -o /dev/null -w '%{url_effective}' \
      "https://github.com/$REPO/releases/latest"
  ) || die "Could not reach GitHub. Check your connection and try again."

  # No releases at all lands on /releases, not on a tag page.
  case "$LATEST_URL" in
    */releases/tag/*) TAG="${LATEST_URL##*/}" ;;
    *) die "Could not determine the latest version." ;;
  esac
else
    TAG="$REQUESTED_VERSION"
fi

VERSION="${TAG#v}"

DMG_NAME="${APP_NAME}_${VERSION}_${ARCH_SUFFIX}.dmg"
DMG_URL="https://github.com/$REPO/releases/download/$TAG/$DMG_NAME"

info "$APP_NAME $TAG ($ARCH_LABEL)"

# ---------------------------------------------------------------------------
# Download
# ---------------------------------------------------------------------------

TMP_DIR=$(mktemp -d) ||
    die "Could not create temporary directory."

DMG_PATH="$TMP_DIR/$DMG_NAME"

step "Downloading $DMG_NAME"

curl -fL --progress-bar "$DMG_URL" -o "$DMG_PATH" ||
    die "Download failed. Verify that this release has a $ARCH_LABEL build."

[ -s "$DMG_PATH" ] ||
    die "Downloaded disk image is empty."

# ---------------------------------------------------------------------------
# Mount and validate
# ---------------------------------------------------------------------------

step "Mounting disk image"

MOUNT_POINT="$TMP_DIR/mnt"

mkdir -p "$MOUNT_POINT"

hdiutil attach "$DMG_PATH" \
    -mountpoint "$MOUNT_POINT" \
    -nobrowse \
    -readonly \
    -quiet ||
    die "Could not mount disk image."

SOURCE_APP="$MOUNT_POINT/$APP_NAME.app"

[ -d "$SOURCE_APP" ] ||
    die "$APP_NAME.app was not found inside the disk image."

[ -d "$INSTALL_DIR" ] ||
    die "Installation directory does not exist: $INSTALL_DIR"

# ---------------------------------------------------------------------------
# Stage the new application before replacing the current installation
# ---------------------------------------------------------------------------

step "Preparing application"

STAGED_APP="$TMP_DIR/$APP_NAME.app"

cp -R "$SOURCE_APP" "$STAGED_APP" ||
    die "Could not stage application."

[ -d "$STAGED_APP/Contents" ] ||
    die "Staged application bundle is invalid."

# ---------------------------------------------------------------------------
# Install
# ---------------------------------------------------------------------------

TARGET_APP="$INSTALL_DIR/$APP_NAME.app"
LEGACY_APP="$INSTALL_DIR/$LEGACY_APP_NAME.app"

BACKUP_APP="$TMP_DIR/$APP_NAME.previous.app"

if [ -d "$TARGET_APP" ]; then
    step "Backing up previous installation"

    $SUDO cp -R "$TARGET_APP" "$BACKUP_APP" ||
        die "Could not back up existing application."
fi

step "Installing to $INSTALL_DIR"

if [ -d "$TARGET_APP" ]; then
    $SUDO rm -rf "$TARGET_APP" ||
        die "Could not remove existing application."
fi

if ! $SUDO cp -R "$STAGED_APP" "$TARGET_APP"; then
    info "Installation failed. Attempting rollback."

    if [ -d "$BACKUP_APP" ]; then
        $SUDO cp -R "$BACKUP_APP" "$TARGET_APP" ||
            info "Warning: automatic rollback failed."
    fi

    die "Could not install $APP_NAME."
fi

# ---------------------------------------------------------------------------
# Remove legacy bundle
# ---------------------------------------------------------------------------

if [ -d "$LEGACY_APP" ]; then
    step "Removing legacy $LEGACY_APP_NAME.app"

    $SUDO rm -rf "$LEGACY_APP" ||
        info "Warning: could not remove legacy application."
fi

# ---------------------------------------------------------------------------
# Quarantine note
# ---------------------------------------------------------------------------

# Do not recursively clear extended attributes by default.
# Preserve downloaded app metadata and rely on normal macOS security checks.

# ---------------------------------------------------------------------------
# Finish
# ---------------------------------------------------------------------------

hdiutil detach "$MOUNT_POINT" -quiet 2>/dev/null || true
MOUNT_POINT=""

printf '\n\033[1;32m✓\033[0m %s %s installed to %s\n\n' \
    "$APP_NAME" "$TAG" "$INSTALL_DIR"

info "Launch with: open -a $APP_NAME"
info "Future updates can be installed using this script."

printf '\n'
