#!/usr/bin/env bash
# Drives the Windows test VM from this machine (docs/ARCHITECTURE.md §9).
#
#   win-vm.sh sync                 copy the working tree (tracked + untracked, not ignored) to C:\src\refdesk
#   win-vm.sh check                sync, then the gate in the VM: fmt, clippy, all tests (--features embedded),
#                                  with a temporary folder named in the 8.3 form like the CI runner's
#   win-vm.sh build [CARGO ARGS]   sync, then cargo build -p refdesk in the VM
#   win-vm.sh run [ARG...]         start C:\t\debug\refdesk.exe on the VM's desktop with a fresh data folder
#   win-vm.sh stop                 end refdesk.exe in the VM
#   win-vm.sh shot FILE.png        screenshot of the VM's whole screen
#   win-vm.sh type TEXT            type text with the VM's keyboard
#   win-vm.sh key COMBO...         press keys, e.g. ctrl+f, alt+f4, enter, esc, f1, ctrl+shift+p
#   win-vm.sh desktop PS-COMMAND   run PowerShell on the VM's desktop (for UI Automation), print its output
#   win-vm.sh ssh [PS-COMMAND]     PowerShell in the VM (interactive without a command)
#   win-vm.sh hold COMMAND...      run COMMAND holding the VM's lock; win-vm.sh calls inside it go through
#
# Environment: REFDESK_VM (default refdesk-win11), REFDESK_VM_PORT (2222). The key and the password
# live in ~/.cache/refdesk-vm/. Only one checker should use the VM at a time; a lock enforces it.
# The lock lasts for one win-vm.sh call, and `ssh` does not take it: a build started with `ssh` after
# `sync` belongs inside `hold`, e.g. win-vm.sh hold bash -c 'scripts/win-vm.sh sync && scripts/win-vm.sh ssh ...'.
set -euo pipefail

vm="${REFDESK_VM:-refdesk-win11}"
port="${REFDESK_VM_PORT:-2222}"
state="$HOME/.cache/refdesk-vm"
root="$(cd "$(dirname "$0")/.." && pwd)"
ssh_opts=(-i "$state/id_ed25519" -p "$port" -o BatchMode=yes -o ConnectTimeout=10
          -o StrictHostKeyChecking=accept-new -o UserKnownHostsFile="$state/known_hosts")
target='refdesk@127.0.0.1'
# Tools installed for the machine are on PATH after a new logon; cargo may sit in the profile.
prelude='[Console]::OutputEncoding = [Text.Encoding]::UTF8; $env:Path = [Environment]::GetEnvironmentVariable("Path","Machine") + ";" + [Environment]::GetEnvironmentVariable("Path","User") + ";$env:USERPROFILE\.cargo\bin"; $env:CARGO_TARGET_DIR = "C:\t"; $ErrorActionPreference = "Stop";'

die() { echo "win-vm.sh: $*" >&2; exit 2; }

vm_ssh() { ssh "${ssh_opts[@]}" "$target" "$@"; }

# Runs a PowerShell command in the VM and fails when it fails.
vm_ps() { vm_ssh "$prelude $1"; }

lock() {
    # Inside `hold` the lock is already ours; taking it again on a new descriptor would wait forever.
    [ -z "${REFDESK_VM_LOCK_HELD:-}" ] || return 0
    exec 9>"$state/lock"
    flock -n 9 || { echo "win-vm.sh: waiting for another user of the VM..." >&2; flock 9; }
}

# Copies the tracked and untracked files of this checkout to C:\src\refdesk. Several worktrees share
# the build folder C:\t, so the files are extracted with the current time (tar -m): with their own
# older times, cargo would take another worktree's newer build of the workspace crates as up to date.
sync_tree() {
    local tar
    tar="$(mktemp --suffix=.tar)"
    (cd "$root" && git ls-files -co --exclude-standard -z | tar --null -T - -cf "$tar")
    scp -q -i "$state/id_ed25519" -P "$port" -o BatchMode=yes -o UserKnownHostsFile="$state/known_hosts" \
        "$tar" "$target:C:/src/refdesk.tar"
    rm -f "$tar"
    vm_ps 'if (Test-Path C:\src\refdesk) { Remove-Item -Recurse -Force C:\src\refdesk }
        New-Item -ItemType Directory C:\src\refdesk | Out-Null
        tar -xmf C:\src\refdesk.tar -C C:\src\refdesk; if ($LASTEXITCODE) { exit 1 }
        Remove-Item C:\src\refdesk.tar'
}

# Writes a PowerShell script into the VM and runs it on the logged-in desktop through a scheduled task
# (processes started over SSH are not on the desktop). Waits for it when $3 is "wait".
on_desktop() {
    local name="$1" body="$2" mode="${3:-}"
    local file="C:\\src\\run\\$name.ps1"
    printf '%s\r\n' "$body" | vm_ssh "New-Item -ItemType Directory -Force C:\src\run | Out-Null; \$input | Set-Content -Encoding utf8 '$file'"
    local action="New-ScheduledTaskAction -Execute 'powershell.exe' -Argument '-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File $file'"
    vm_ps "\$a = $action
        \$p = New-ScheduledTaskPrincipal -UserId \$env:USERNAME -LogonType Interactive -RunLevel Limited
        Register-ScheduledTask -TaskName refdesk-$name -Action \$a -Principal \$p -Force | Out-Null
        Start-ScheduledTask -TaskName refdesk-$name"
    if [ "$mode" = wait ]; then
        vm_ps "Start-Sleep -Milliseconds 300
            for (\$i = 0; \$i -lt 600; \$i++) {
                if ((Get-ScheduledTask -TaskName refdesk-$name).State -ne 'Running') { break }
                Start-Sleep -Milliseconds 200 }"
    fi
}

scancodes() {
    python3 -I - "$@" <<'EOF'
import sys
base = {
    **{c: 0x10 + i for i, c in enumerate("qwertyuiop")},
    **{c: 0x1e + i for i, c in enumerate("asdfghjkl")},
    **{c: 0x2c + i for i, c in enumerate("zxcvbnm")},
    **{str(d): 0x02 + (d - 1) for d in range(1, 10)}, "0": 0x0b,
    **{f"f{i}": 0x3b + i - 1 for i in range(1, 11)}, "f11": 0x57, "f12": 0x58,
    "enter": 0x1c, "esc": 0x01, "tab": 0x0f, "space": 0x39, "backspace": 0x0e,
    "minus": 0x0c, "equal": 0x0d, "plus": 0x0d, "comma": 0x33, "period": 0x34, "slash": 0x35,
    "backslash": 0x2b, "ctrl": 0x1d, "shift": 0x2a, "alt": 0x38,
}
extended = {"up": 0x48, "down": 0x50, "left": 0x4b, "right": 0x4d, "home": 0x47, "end": 0x4f,
            "pgup": 0x49, "pgdn": 0x51, "delete": 0x53, "win": 0x5b}
out = []
for combo in sys.argv[1:]:
    keys = combo.lower().split("+")
    down, up = [], []
    for k in keys:
        if k in base:
            down.append(f"{base[k]:02x}"); up.insert(0, f"{base[k] | 0x80:02x}")
        elif k in extended:
            down += ["e0", f"{extended[k]:02x}"]; up[:0] = ["e0", f"{extended[k] | 0x80:02x}"]
        else:
            sys.exit(f"unknown key: {k}")
    out.append(" ".join(down + up))
print("\n".join(out))
EOF
}

cmd="${1:-}"
[ -n "$cmd" ] || { sed -n '2,15p' "$0" | sed 's/^# \{0,1\}//'; exit 2; }
shift
case "$cmd" in
    sync) lock; sync_tree ;;
    check)
        lock; sync_tree
        # The tests get a temporary folder with a short 8.3 name, as on the GitHub runner
        # (C:\Users\RUNNER~1\...): a test that compares a temporary path with the path refdesk
        # keeps (made long by canonical) fails here too.
        vm_ps 'New-Item -ItemType Directory -Force C:\src\refdesk-temp | Out-Null
            $env:TEMP = $env:TMP = (cmd /c "for %I in (C:\src\refdesk-temp) do @echo %~sI").Trim()
            cd C:\src\refdesk
            cargo fmt --all --check; if ($LASTEXITCODE) { exit 1 }
            cargo clippy --workspace --all-targets --features embedded -- -D warnings; if ($LASTEXITCODE) { exit 1 }
            cargo test --workspace --features embedded --no-fail-fast; if ($LASTEXITCODE) { exit 1 }'
        ;;
    build)
        lock; sync_tree
        vm_ps "cd C:\\src\\refdesk; cargo build -p refdesk $*; if (\$LASTEXITCODE) { exit 1 }"
        ;;
    run)
        # A fresh data folder per run, like XDG_* on Linux: the app never sees earlier state.
        list="'--no-single-instance'"
        for a in "$@"; do list+=", '${a//\'/\'\'}'"; done
        on_desktop app "\$r = 'C:\\src\\run\\data-' + (Get-Random)
\$env:APPDATA = \"\$r\\roaming\"; \$env:LOCALAPPDATA = \"\$r\\local\"
New-Item -ItemType Directory -Force \$env:APPDATA, \$env:LOCALAPPDATA | Out-Null
Start-Process -FilePath C:\\t\\debug\\refdesk.exe -ArgumentList @($list)"
        ;;
    stop) vm_ps 'Stop-Process -Name refdesk -Force -ErrorAction SilentlyContinue' ;;
    shot)
        [ $# -eq 1 ] || die "shot needs a file name"
        VBoxManage controlvm "$vm" screenshotpng "$(realpath -m "$1")"
        ;;
    type)
        [ $# -ge 1 ] || die "type needs text"
        VBoxManage controlvm "$vm" keyboardputstring "$*"
        ;;
    key)
        [ $# -ge 1 ] || die "key needs at least one combination"
        while read -r codes; do
            # shellcheck disable=SC2086 # one argument per scancode
            VBoxManage controlvm "$vm" keyboardputscancode $codes
        done < <(scancodes "$@")
        ;;
    desktop)
        [ $# -ge 1 ] || die "desktop needs a PowerShell command"
        on_desktop desktop "\$ErrorActionPreference = 'Continue'
& { $* } *> C:\\src\\run\\desktop.out" wait
        vm_ps 'Get-Content -Encoding utf8 C:\src\run\desktop.out -ErrorAction SilentlyContinue'
        ;;
    ssh) if [ $# -eq 0 ]; then ssh -t "${ssh_opts[@]}" "$target"; else vm_ps "$*"; fi ;;
    hold)
        [ $# -ge 1 ] || die "hold needs a command"
        # The descriptor stays open in COMMAND, so the lock lasts until it ends.
        lock
        REFDESK_VM_LOCK_HELD=1 exec "$@"
        ;;
    *) die "unknown command: $cmd" ;;
esac
