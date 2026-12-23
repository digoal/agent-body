#!/usr/bin/env sh
# Agent Body one-liner installer (POSIX sh).
# Downloads signed release tarballs from GitHub Releases, verifies SHA-256,
# atomically installs `agent-body`, and runs `agent-body init --profile core`.

set -eu

REPO="${AGENT_BODY_REPO:-digoal/agent-body}"
VERSION="${AGENT_BODY_VERSION:-latest}"
BIN_DIR="${AGENT_BODY_BIN_DIR:-$HOME/.local/bin}"
PROFILE="${AGENT_BODY_PROFILE:-core}"
CLIENT="${AGENT_BODY_CLIENT:-}"
MIRROR="${AGENT_BODY_MIRROR:-}"
NO_INIT=0
DRY_RUN=0
TARBALL=""

usage() {
  cat <<'EOF'
Agent Body One-Liner Installer

Usage:
  install.sh [OPTIONS]

Options:
  --version <tag>       Release tag to install (default: latest, e.g. v1.4.0)
  --bin-dir <dir>       Destination directory for binary (default: ~/.local/bin)
  --profile <profile>   MCP tool profile passed to `init`: core | minimal | dev | ops | full (default: core)
  --client <client>     Optional client for `init`: claude | cursor | codex | agy | hermes | git
  --mirror <prefix>     Optional GitHub download mirror prefix for tarball (SHA-256 stays direct)
  --no-init             Install binary only; skip running `agent-body init`
  --dry-run             Print resolved URLs/paths and exit without downloading or writing
  --tarball <path>      Install from local .tar.gz (requires <path>.sha256); skips download
  -h, --help            Show this help message

Environment overrides:
  AGENT_BODY_VERSION, AGENT_BODY_BIN_DIR, AGENT_BODY_PROFILE, AGENT_BODY_CLIENT, AGENT_BODY_REPO, AGENT_BODY_MIRROR
EOF
}

die() {
  printf 'ERROR: %s\n' "$*" >&2
  exit 1
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --version)
      [ "$#" -ge 2 ] || die "--version requires a value"
      VERSION="$2"
      shift 2
      ;;
    --bin-dir)
      [ "$#" -ge 2 ] || die "--bin-dir requires a value"
      BIN_DIR="$2"
      shift 2
      ;;
    --profile)
      [ "$#" -ge 2 ] || die "--profile requires a value"
      PROFILE="$2"
      shift 2
      ;;
    --client)
      [ "$#" -ge 2 ] || die "--client requires a value"
      CLIENT="$2"
      shift 2
      ;;
    --mirror)
      [ "$#" -ge 2 ] || die "--mirror requires a value"
      MIRROR="$2"
      shift 2
      ;;
    --no-init)
      NO_INIT=1
      shift
      ;;
    --dry-run)
      DRY_RUN=1
      shift
      ;;
    --tarball)
      [ "$#" -ge 2 ] || die "--tarball requires a path"
      TARBALL="$2"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      die "Unknown option: $1 (run with --help)"
      ;;
  esac
done

case "$PROFILE" in
  core|minimal|dev|ops|full) ;;
  *) die "Unsupported --profile '$PROFILE' (expected: core | minimal | dev | ops | full)" ;;
esac

detect_asset() {
  os="$(uname -s)"
  arch="$(uname -m)"
  case "${os}:${arch}" in
    Linux:x86_64|Linux:amd64)
      printf 'agent-body-linux-x86_64.tar.gz\n'
      ;;
    Linux:aarch64|Linux:arm64)
      printf 'agent-body-linux-arm64.tar.gz\n'
      ;;
    Darwin:arm64|Darwin:aarch64)
      printf 'agent-body-macos-arm64.tar.gz\n'
      ;;
    Darwin:x86_64|Darwin:amd64)
      printf 'agent-body-macos-x86_64.tar.gz\n'
      ;;
    *)
      die "Unsupported platform ${os}/${arch}. Prebuilt binaries cover Linux/macOS x86_64 & arm64; see INSTALL.md to build from source with \`cargo build --locked --release\`."
      ;;
  esac
}

compute_sha256() {
  target_file="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$target_file" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$target_file" | awk '{print $1}'
  else
    die "Neither \`sha256sum\` nor \`shasum\` is installed; refusing unverified binary installation."
  fi
}

ASSET_NAME="$(detect_asset)"

if [ -n "$TARBALL" ]; then
  ASSET_URL="file://${TARBALL}"
  SHA_URL="file://${TARBALL}.sha256"
else
  if [ "$VERSION" = "latest" ]; then
    DIRECT_ASSET_URL="https://github.com/${REPO}/releases/latest/download/${ASSET_NAME}"
  else
    DIRECT_ASSET_URL="https://github.com/${REPO}/releases/download/${VERSION}/${ASSET_NAME}"
  fi
  # SHA-256 校验文件始终直连 GitHub 信任根获取，仅大体积 tarball 允许走镜像加速
  SHA_URL="${DIRECT_ASSET_URL}.sha256"
  if [ -n "$MIRROR" ]; then
    case "$MIRROR" in
      */|*=) ASSET_URL="${MIRROR}${DIRECT_ASSET_URL}" ;;
      *)     ASSET_URL="${MIRROR}/${DIRECT_ASSET_URL}" ;;
    esac
  else
    ASSET_URL="${DIRECT_ASSET_URL}"
  fi
fi

INIT_PREVIEW="${BIN_DIR}/agent-body init --profile ${PROFILE}"
if [ -n "$CLIENT" ]; then
  INIT_PREVIEW="${INIT_PREVIEW} --client ${CLIENT}"
fi

if [ "$DRY_RUN" -eq 1 ]; then
  printf 'Agent Body install dry-run (no download or filesystem writes):\n'
  printf '  Asset:       %s\n' "$ASSET_NAME"
  printf '  Tarball URL: %s\n' "$ASSET_URL"
  printf '  SHA-256 URL: %s\n' "$SHA_URL"
  printf '  Install to:  %s/agent-body\n' "$BIN_DIR"
  if [ "$NO_INIT" -eq 1 ]; then
    printf '  Post-step:   skipped (--no-init)\n'
  else
    printf '  Post-step:   %s\n' "$INIT_PREVIEW"
  fi
  exit 0
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/agent-body-install.XXXXXX")"
STAGED_BIN=""
cleanup() {
  if [ -n "$STAGED_BIN" ] && [ -f "$STAGED_BIN" ]; then
    rm -f "$STAGED_BIN"
  fi
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT INT TERM

if [ -n "$TARBALL" ]; then
  [ -f "$TARBALL" ] || die "Local tarball not found: $TARBALL"
  [ -f "${TARBALL}.sha256" ] || die "Local checksum file not found: ${TARBALL}.sha256"
  LOCAL_TGZ="$TARBALL"
  LOCAL_SHA="${TARBALL}.sha256"
else
  command -v curl >/dev/null 2>&1 || die "\`curl\` is required to download release artifacts."
  LOCAL_TGZ="${TMP_DIR}/${ASSET_NAME}"
  LOCAL_SHA="${TMP_DIR}/${ASSET_NAME}.sha256"
  printf 'Downloading %s...\n' "$ASSET_URL"
  if [ -z "$MIRROR" ]; then
    printf '(tip: slow network? pipe to `AGENT_BODY_MIRROR=https://gh-proxy.com/ sh` or pass `--mirror <prefix>`; .sha256 always verifies directly from GitHub.)\n'
  fi
  if [ ! -t 2 ]; then
    printf '(non-interactive: no progress bar; slow networks may take several minutes. Stalls >60s below 1KB/s abort and retry.)\n'
  fi
  if [ -t 2 ]; then
    curl -fL -# -C - --retry 3 --connect-timeout 15 --speed-limit 1024 --speed-time 60 -o "$LOCAL_TGZ" "$ASSET_URL" \
      || curl -fL -# --retry 2 --connect-timeout 15 --speed-limit 1024 --speed-time 60 -o "$LOCAL_TGZ" "$ASSET_URL" \
      || die "Failed to download ${ASSET_URL} (verify release tag/network/mirror or see INSTALL.md)"
  else
    curl -fsSL -C - --retry 3 --connect-timeout 15 --speed-limit 1024 --speed-time 60 -o "$LOCAL_TGZ" "$ASSET_URL" \
      || curl -fsSL --retry 2 --connect-timeout 15 --speed-limit 1024 --speed-time 60 -o "$LOCAL_TGZ" "$ASSET_URL" \
      || die "Failed to download ${ASSET_URL} (verify release tag/network/mirror or see INSTALL.md)"
  fi
  curl -fsSL --retry 3 --connect-timeout 15 --speed-limit 1024 --speed-time 60 -o "$LOCAL_SHA" "$SHA_URL" \
    || die "Failed to download ${SHA_URL}; refusing unverified install."
fi

EXPECTED_SHA="$(awk 'NR==1 {print $1}' "$LOCAL_SHA")"
[ "${#EXPECTED_SHA}" -eq 64 ] || die "Malformed SHA-256 checksum file: $LOCAL_SHA"
ACTUAL_SHA="$(compute_sha256 "$LOCAL_TGZ")"
[ "$EXPECTED_SHA" = "$ACTUAL_SHA" ] || die "SHA-256 mismatch! expected=${EXPECTED_SHA} actual=${ACTUAL_SHA}"
printf 'Verified SHA-256: %s\n' "$ACTUAL_SHA"

EXTRACT_DIR="${TMP_DIR}/extract"
mkdir -p "$EXTRACT_DIR"
tar -xzf "$LOCAL_TGZ" -C "$EXTRACT_DIR"

SRC_BIN=""
if [ -f "${EXTRACT_DIR}/agent-body" ]; then
  SRC_BIN="${EXTRACT_DIR}/agent-body"
else
  SRC_BIN="$(find "$EXTRACT_DIR" -maxdepth 3 -type f -name 'agent-body' | head -n 1 || true)"
fi
[ -n "$SRC_BIN" ] && [ -f "$SRC_BIN" ] || die "Archive did not contain an \`agent-body\` binary."

mkdir -p "$BIN_DIR"
STAGED_BIN="${BIN_DIR}/.agent-body.new.$$"
TARGET_BIN="${BIN_DIR}/agent-body"
cp "$SRC_BIN" "$STAGED_BIN"
chmod 755 "$STAGED_BIN"

check_linux_runtime_deps() {
  bin_path="$1"
  [ "$(uname -s)" = "Linux" ] || return 0
  if "$bin_path" --version >/dev/null 2>&1; then
    return 0
  fi
  ldd_out=""
  if command -v ldd >/dev/null 2>&1; then
    ldd_out="$(ldd "$bin_path" 2>&1 || true)"
  fi
  if printf '%s' "$ldd_out" | grep -q 'libstdc++\.so\.6.*not found'; then
    die "Missing runtime library \`libstdc++.so.6\`. Install it first: Debian/Ubuntu: \`sudo apt-get install -y libstdc++6\`; RHEL/Fedora: \`sudo dnf install -y libstdc++\`; Alpine: \`apk add --no-cache libstdc++ gcompat\`."
  fi
  if printf '%s' "$ldd_out" | grep -Eq 'libc\.so\.6.*not found|ld-linux.*not found|Error loading shared library'; then
    die "Missing glibc dynamic linker (e.g., Alpine musl). Install compatibility packages first: \`apk add --no-cache libstdc++ gcompat\`."
  fi
  die "Staged binary $bin_path failed to execute \`--version\`. Check dynamic library dependencies with \`ldd $bin_path\`."
}

check_linux_runtime_deps "$STAGED_BIN"
mv -f "$STAGED_BIN" "$TARGET_BIN"
STAGED_BIN=""
printf 'Installed %s (%s)\n' "$TARGET_BIN" "$("$TARGET_BIN" --version 2>/dev/null || printf 'executable ready')"

case ":${PATH:-}:" in
  *":${BIN_DIR}:"*) ;;
  *)
    printf '\nAdd %s to your PATH:\n  export PATH="%s:$PATH"\n' "$BIN_DIR" "$BIN_DIR"
    ;;
esac

if [ "$NO_INIT" -eq 0 ]; then
  if "$TARGET_BIN" init --help >/dev/null 2>&1; then
    if [ -n "$CLIENT" ]; then
      "$TARGET_BIN" init --profile "$PROFILE" --client "$CLIENT"
    else
      "$TARGET_BIN" init --profile "$PROFILE"
    fi
  else
    printf '\nNote: installed binary does not include `init` (introduced in v1.2.3).\n'
    printf 'Run onboarding fallback checks:\n  %s preflight\n  %s body manifest\n' "$TARGET_BIN" "$TARGET_BIN"
    "$TARGET_BIN" preflight
    "$TARGET_BIN" body manifest
  fi
fi
