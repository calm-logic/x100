#!/usr/bin/env bash
# Build and install the native Windows release build of x100 (`x100-app.exe` and `x100.exe`) with
# a Start Menu shortcut, and keep the WSL daemon binaries and the builder's MCP server (`x100-mcp`)
# in `~/.cargo/bin` at the same build so the client and daemon handshakes match.
#
# Run from WSL inside the repository:
#   scripts/install-windows.sh [--windows-only]

set -euo pipefail

WINDOWS_ONLY=0
for arg in "$@"; do
    case "$arg" in
        --windows-only) WINDOWS_ONLY=1 ;;
        -h|--help)
            echo "usage: scripts/install-windows.sh [--windows-only]"
            exit 0
            ;;
        *)
            echo "install-windows.sh: unknown argument: $arg" >&2
            exit 2
            ;;
    esac
done

REPO=$(cd "$(dirname "$0")/.." && pwd)
PS=(powershell.exe -NoProfile -NonInteractive -Command)

WIN_USER=${WIN_USER:-$("${PS[@]}" '$env:USERNAME' < /dev/null | tr -d '\r\n')}
WIN_LOCALAPPDATA=$("${PS[@]}" '$env:LOCALAPPDATA' < /dev/null | tr -d '\r\n')
WIN_APPDATA=$("${PS[@]}" '$env:APPDATA' < /dev/null | tr -d '\r\n')
WIN_USERPROFILE=$("${PS[@]}" '$env:USERPROFILE' < /dev/null | tr -d '\r\n')

WIN_BUILD_WSL=${WIN_BUILD_WSL:-"/mnt/c/Users/${WIN_USER}/x100"}
WIN_BUILD_WIN=$(wslpath -w "$WIN_BUILD_WSL")
WIN_INSTALL_DIR="${WIN_LOCALAPPDATA}\\Programs\\x100"
WIN_SHORTCUT="${WIN_APPDATA}\\Microsoft\\Windows\\Start Menu\\Programs\\x100.lnk"

if [ "$WINDOWS_ONLY" -eq 0 ]; then
    echo "==> Building WSL release binaries (x100d, x100d-sandbox, x100-orchestrate, x100, x100-app, x100-mcp)"
    cargo build --manifest-path "$REPO/Cargo.toml" --release -p x100d -p x100-orchestrate -p x100-tui -p x100-app -p x100-mcp

    BIN_DIR="$HOME/.cargo/bin"
    mkdir -p "$BIN_DIR"
    for bin in x100d x100d-sandbox x100-orchestrate x100d-fake-harness x100 x100-app x100-mcp; do
        src="$REPO/target/release/$bin"
        if [ -f "$src" ]; then
            # Copy to a sibling temp file then rename so a running binary is replaced atomically
            # instead of failing with ETXTBSY.
            cp "$src" "$BIN_DIR/$bin.new"
            mv -f "$BIN_DIR/$bin.new" "$BIN_DIR/$bin"
        fi
    done
    echo "    Installed WSL binaries to $BIN_DIR"
fi

echo "==> Syncing workspace sources to $WIN_BUILD_WSL"
mkdir -p "$WIN_BUILD_WSL/crates"
rsync -t --no-perms --no-owner --no-group --modify-window=2 \
    "$REPO/Cargo.toml" "$REPO/Cargo.lock" "$REPO/rust-toolchain.toml" "$WIN_BUILD_WSL/"
rsync -rt --delete --no-perms --no-owner --no-group --modify-window=2 \
    "$REPO/crates/" "$WIN_BUILD_WSL/crates/"

echo "==> Building Windows release binaries in $WIN_BUILD_WIN"
"${PS[@]}" "
\$ErrorActionPreference = 'Stop'
Set-Location '$WIN_BUILD_WIN'
cargo build --release -p x100-app -p x100-tui
if (\$LASTEXITCODE -ne 0) { exit \$LASTEXITCODE }
cargo build --release -p x100-preview --features webview2
if (\$LASTEXITCODE -ne 0) { exit \$LASTEXITCODE }
" < /dev/null

echo "==> Installing Windows binaries to $WIN_INSTALL_DIR and updating Start Menu shortcut"
"${PS[@]}" "
\$ErrorActionPreference = 'Stop'
\$installDir = '$WIN_INSTALL_DIR'
New-Item -ItemType Directory -Force -Path \$installDir | Out-Null

# Remove stale binaries left behind from earlier installs once their processes have exited.
Get-ChildItem -Path \$installDir -Filter '*.old' -ErrorAction SilentlyContinue | ForEach-Object {
    Remove-Item -Force \$_.FullName -ErrorAction SilentlyContinue
}

\$replacedRunning = \$false
foreach (\$pair in @(
    @('$WIN_BUILD_WIN\\target\\release\\x100-app.exe', (Join-Path \$installDir 'x100-app.exe')),
    @('$WIN_BUILD_WIN\\target\\release\\x100-preview.exe', (Join-Path \$installDir 'x100-preview.exe')),
    @('$WIN_BUILD_WIN\\target\\release\\x100.exe', (Join-Path \$installDir 'x100.exe')),
    @('$WIN_BUILD_WIN\\crates\\x100-app\\assets\\x100.ico', (Join-Path \$installDir 'x100.ico'))
)) {
    \$src = \$pair[0]
    \$dst = \$pair[1]
    try {
        Copy-Item -Force -Path \$src -Destination \$dst
    } catch {
        # Windows blocks overwriting a running executable, but allows renaming it in the same
        # directory so the new binary can take its place without closing the app first.
        if (Test-Path \$dst) {
            try {
                \$stamp = Get-Date -Format 'yyyyMMddHHmmssfff'
                \$stale = \"\$dst.\$stamp.old\"
                Move-Item -Force -Path \$dst -Destination \$stale
                Copy-Item -Force -Path \$src -Destination \$dst
                \$replacedRunning = \$true
                continue
            } catch {
                Write-Error \"Could not update \$dst (close any running x100 window and re-run): \$_\"
                exit 1
            }
        }
        Write-Error \"Could not update \${dst}: \$_\"
        exit 1
    }
}
if (\$replacedRunning) {
    Write-Host '    Replaced a running binary; reopen x100 to use the new build.'
}

\$shell = New-Object -ComObject WScript.Shell
\$lnk = \$shell.CreateShortcut('$WIN_SHORTCUT')
\$lnk.TargetPath = Join-Path \$installDir 'x100-app.exe'
\$lnk.WorkingDirectory = '$WIN_USERPROFILE'
\$lnk.IconLocation = (Join-Path \$installDir 'x100-app.exe') + ',0'
\$lnk.Description = 'x100 - The agentic management environment'
\$lnk.Save()
" < /dev/null

echo "==> Done"
echo "    App:        $WIN_INSTALL_DIR\\x100-app.exe"
echo "    CLI:        $WIN_INSTALL_DIR\\x100.exe"
echo "    Start Menu: $WIN_SHORTCUT"

PID_FILE="${X100_DATA_DIR:-${XDG_DATA_HOME:-$HOME/.local/share}/x100}/x100d.pid"
if [ -f "$PID_FILE" ]; then
    OLD_PID=$(tr -d '[:space:]' < "$PID_FILE")
    if [ -n "$OLD_PID" ] && kill -0 "$OLD_PID" 2>/dev/null; then
        EXE_LINK=$(readlink "/proc/$OLD_PID/exe" 2>/dev/null || true)
        case "$EXE_LINK" in
            *"(deleted)"*)
                echo ""
                echo "Note: the running x100d (pid $OLD_PID) is the build this replaced."
                echo "It starts again on the new one by itself once no agent turn runs (within 30 s),"
                echo "or drains after its upgrade_wait setting. A build from before 2026-12-01 does not:"
                echo "stop it with 'kill $OLD_PID'."
                ;;
        esac
    fi
fi
