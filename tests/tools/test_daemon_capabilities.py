#!/usr/bin/env python3
"""The preflight must never invoke an installer or request root authorization."""
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
with tempfile.TemporaryDirectory(prefix='adrenalina-capabilities-') as temp:
    temp = Path(temp)
    (temp / 'info').write_text('app-path=/var/lib/flatpak/app/io.github.HawkofLight.EmberGPU/x86_64/master/abcdef/files\napp-commit=abcdef\n')
    mock = temp / 'flatpak-spawn'
    mock.write_text('''#!/usr/bin/env bash
set -eu
[ "$1" = --host ]; shift
case "$1" in
  sh)
    case "$3" in
      *pkexec*) [ "$CAPABILITY_CASE" != no-polkit ] ;;
      *bash*) echo /usr/bin/bash ;;
      *) exit 95 ;;
    esac ;;
  systemctl)
    case "$2" in
      --version) exit 0 ;;
      cat) [ "$CAPABILITY_CASE" = existing-unit ] ;;
      *) exit 95 ;;
    esac ;;
  test) [ "$CAPABILITY_CASE" != no-systemd ] ;;
  *) echo 'unexpected mutation or privilege request' >&2; exit 95 ;;
esac
''')
    mock.chmod(0o755)
    for case, expected in [('supported', 0), ('no-systemd', 3), ('no-polkit', 3), ('existing-unit', 4)]:
        env = dict(os.environ, PATH=f'{temp}:{os.environ["PATH"]}', FLATPAK_ID='io.github.HawkofLight.EmberGPU', FLATPAK_INFO_FILE=str(temp/'info'), CAPABILITY_CASE=case)
        result = subprocess.run(['bash', str(ROOT/'flatpak/install-lactd.sh'), '--check'], env=env, capture_output=True, text=True)
        assert result.returncode == expected, (case, result.returncode, result.stderr)
        print(f'{case}: expected exit {expected}, no privileged commands')
