"""Exercise Crossterm's SGR mouse handling in an isolated Unix terminal."""
import errno
import fcntl
import json
import os
from pathlib import Path
import pty
import select
import signal
import struct
import sys
import tempfile
import termios
import time


def wait_for(fd, marker):
    output = bytearray()
    deadline = time.monotonic() + 5
    while marker not in output:
        remaining = deadline - time.monotonic()
        if remaining <= 0 or not select.select([fd], [], [], remaining)[0]:
            raise AssertionError(f"Missing {marker!r}: {output[-200:]!r}")
        chunk = os.read(fd, 65536)
        if not chunk:
            raise AssertionError(f"Terminal closed before {marker!r}")
        output.extend(chunk)


def check(binary, root):
    config = root / 'config/crossoff/config.toml'
    data = root / 'data/crossoff/data.json'
    config.parent.mkdir(parents=True)
    data.parent.mkdir(parents=True)
    config.write_text('storage = "single-file"\n')
    seed = json.loads((Path(__file__).parents[1] / 'demo/seed.json').read_text())
    seed['tasks'] = seed['tasks'][:1]
    seed['tasks'][0]['title'] = 'MouseProbe'
    data.write_text(json.dumps(seed))
    pid, fd = pty.fork()
    if pid == 0:
        fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', 35, 120, 0, 0))
        os.execve(binary, [binary], dict(os.environ, XDG_CONFIG_HOME=str(root / 'config'),
                  XDG_DATA_HOME=str(root / 'data'), TERM='xterm-256color'))
    try:
        wait_for(fd, b'MouseProbe')
        # Left press in ToDo, then move to empty space in Done without releasing.
        os.write(fd, b'\x1b[<0;10;9M\x1b[<32;94;17M')
        wait_for(fd, b'MouseProbe')  # the floating copy
        assert json.loads(data.read_text())['tasks'][0]['lane'] == 'Inbox'
        os.write(fd, b'\x1b[<0;94;17mq')
        wait_for(fd, b'\x1b[?1006l')  # capture restored on exit
        deadline = time.monotonic() + 2
        while time.monotonic() < deadline:
            child, status = os.waitpid(pid, os.WNOHANG)
            if child:
                pid = None
                assert status == 0
                break
            # Drain the final restore commands so tcsetattr can finish.
            if select.select([fd], [], [], 0.05)[0]:
                try:
                    os.read(fd, 65536)
                except OSError as error:
                    if error.errno != errno.EIO:  # Linux PTY slave closed
                        raise
        else:
            raise AssertionError('crossoff did not exit')
        task = json.loads(data.read_text())['tasks'][0]
        assert task['lane'] == 'Done' and task['done'] and task['done_at']
    finally:
        os.close(fd)
        if pid and os.waitpid(pid, os.WNOHANG)[0] == 0:
            os.kill(pid, signal.SIGKILL)
            os.waitpid(pid, 0)


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as directory:
        check(sys.argv[1], Path(directory))
