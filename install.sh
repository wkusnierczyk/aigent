#!/bin/sh
set -eu

# aigent install script
# Downloads the latest aigent binary from GitHub Releases.
# Usage: curl -fsSL https://raw.githubusercontent.com/wkusnierczyk/aigent/main/install.sh | sh

REPO="wkusnierczyk/aigent"
INSTALL_DIR="${HOME}/.local/bin"

# Detect OS
OS="$(uname -s)"
case "$OS" in
  Linux)  OS_TARGET="unknown-linux-gnu" ;;
  Darwin) OS_TARGET="apple-darwin" ;;
  *)      echo "Error: unsupported OS: $OS" >&2; exit 1 ;;
esac

# Detect architecture
ARCH="$(uname -m)"
case "$ARCH" in
  x86_64)         ARCH_TARGET="x86_64" ;;
  aarch64|arm64)  ARCH_TARGET="aarch64" ;;
  *)              echo "Error: unsupported architecture: $ARCH" >&2; exit 1 ;;
esac

TARGET="${ARCH_TARGET}-${OS_TARGET}"

# Get latest release tag by following the redirect from /releases/latest
VERSION=$(curl -fsSI "https://github.com/${REPO}/releases/latest" \
  | grep -i '^location:' | sed 's|.*/tag/||;s/[[:space:]]*$//')

if [ -z "$VERSION" ]; then
  echo "Error: failed to determine latest version" >&2
  exit 1
fi

# Download and install
ASSET="aigent-${VERSION}-${TARGET}.tar.gz"
URL="https://github.com/${REPO}/releases/download/${VERSION}/${ASSET}"
CHECKSUM_URL="https://github.com/${REPO}/releases/download/${VERSION}/checksums.txt"

echo "Installing aigent ${VERSION} for ${TARGET}..."
mkdir -p "$INSTALL_DIR"

TMPDIR=$(mktemp -d 2>/dev/null || mktemp -d -t aigent)
trap 'rm -rf "$TMPDIR"' EXIT

# Download archive and checksums
if ! curl -fsSL -o "${TMPDIR}/${ASSET}" "$URL"; then
  echo "Error: download failed — check that a release exists for ${TARGET}" >&2
  exit 1
fi

# Without a checksum nothing is installed: the archive cannot be told from a damaged or
# replaced one.
if ! curl -fsSL -o "${TMPDIR}/checksums.txt" "$CHECKSUM_URL"; then
  echo "Error: could not download checksums.txt for ${VERSION}, cannot verify the archive." >&2
  echo "Nothing was installed." >&2
  exit 1
fi

EXPECTED=$(awk -v asset="${ASSET}" '$2 == asset {print $1}' "${TMPDIR}/checksums.txt")
if [ -z "$EXPECTED" ]; then
  echo "Error: checksums.txt has no checksum for ${ASSET}, cannot verify the archive." >&2
  echo "Nothing was installed." >&2
  exit 1
fi

if command -v sha256sum > /dev/null 2>&1; then
  ACTUAL=$(sha256sum "${TMPDIR}/${ASSET}" | awk '{print $1}')
elif command -v shasum > /dev/null 2>&1; then
  ACTUAL=$(shasum -a 256 "${TMPDIR}/${ASSET}" | awk '{print $1}')
else
  echo "Error: neither sha256sum nor shasum is available, cannot verify checksum." >&2
  echo "Please install sha256sum or shasum and re-run this installer." >&2
  exit 1
fi
if [ "$ACTUAL" != "$EXPECTED" ]; then
  echo "Error: checksum verification failed" >&2
  echo "  Expected: $EXPECTED" >&2
  echo "  Actual:   $ACTUAL" >&2
  exit 1
fi
echo "Checksum verified."

# Extract
tar xzf "${TMPDIR}/${ASSET}" -C "$INSTALL_DIR"
chmod +x "${INSTALL_DIR}/aigent"

# Verify that the binary starts; if it does not, show what it or the system said.
if INSTALLED_VERSION=$("${INSTALL_DIR}/aigent" --version 2> "${TMPDIR}/start-error"); then
  echo "Installed ${INSTALLED_VERSION} to ${INSTALL_DIR}/aigent"
else
  STATUS=$?
  echo "Error: ${INSTALL_DIR}/aigent was installed but does not start (exit status ${STATUS}):" >&2
  sed 's/^/  /' "${TMPDIR}/start-error" >&2
  exit 1
fi

# PATH hint
case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *) echo "Add ${INSTALL_DIR} to your PATH if not already present." ;;
esac
