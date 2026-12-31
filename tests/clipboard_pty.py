"""Read y/Y from another process while crossoff owns the Linux clipboard.

Usage: xvfb-run -a python3 -B tests/clipboard_pty.py target/debug/crossoff
Or in a data-control-capable Wayland session, pass --wayland after the binary.
"""
import json
import os
from pathlib import Path
import select
import subprocess
import sys
import tempfile
import time

from journal_pty import terminal
from mouse_pty import wait_for
from shared_pty import profile, setup


def wait_for_clipboard(fd, command, expected):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        if select.select([fd], [], [], 0.05)[0]:
            os.read(fd, 65536)
        result = subprocess.run(command, capture_output=True, timeout=2)
        if result.returncode == 0 and result.stdout == expected:
            return
    raise AssertionError(f'Clipboard did not receive {expected!r}')


def check(binary, root, wayland):
    env = profile(root / 'profile')
    if wayland:
        env.pop('DISPLAY', None)
        command = ['wl-paste', '--no-newline']
    else:
        env.pop('WAYLAND_DISPLAY', None)
        command = ['xclip', '-selection', 'clipboard', '-out']
    seed = json.loads((Path(__file__).parents[1] / 'demo/seed.json').read_text())
    task = seed['tasks'][0]
    task.update(title='ClipboardProbe', description='Multiline ✓\nsecond line',
                done=False, done_at=None, pinned=False, lane='Inbox',
                due_date=None, label_ids=[], checklist=[])
    setup(env, json.dumps({'tasks': [task], 'labels': []}).encode())
    with terminal(binary, env) as fd:
        wait_for(fd, b'ClipboardProbe')
        os.write(fd, b'\r')
        wait_for(fd, b'markdown')
        os.write(fd, b'y')
        wait_for_clipboard(fd, command,
                           'ClipboardProbe\n\nStatus: Open\n\nMultiline ✓\nsecond line\n'.encode())
        os.write(fd, b'Y')
        wait_for_clipboard(fd, command,
                           '# ClipboardProbe\n\n- Status: Open\n\n## Description\n\nMultiline ✓\nsecond line\n'.encode())
        os.write(fd, b'\x1b[27u')  # task view -> board


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as directory:
        check(str(Path(sys.argv[1]).resolve()), Path(directory), '--wayland' in sys.argv[2:])
    print('Linux clipboard acceptance checks passed')
