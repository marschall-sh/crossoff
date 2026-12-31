"""Exercise two local replicas with the real terminal app, no ownCloud required."""
from contextlib import contextmanager
import fcntl
import json
import os
from pathlib import Path
import pty
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time

from mouse_pty import wait_for


@contextmanager
def terminal(binary, env):
    pid, fd = pty.fork()
    if pid == 0:
        fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', 35, 120, 0, 0))
        os.execve(binary, [binary], env)
    try:
        yield fd
        os.write(fd, b'q')
        wait_for(fd, b'\x1b[?1006l')
        _, status = os.waitpid(pid, 0)
        pid = None
        assert status == 0
    finally:
        os.close(fd)
        if pid and not os.waitpid(pid, os.WNOHANG)[0]:
            os.kill(pid, signal.SIGKILL)
            os.waitpid(pid, 0)


def leave_saved_task(fd):
    # CSI-u Escape is unambiguous when multiple keystrokes are sent in one write.
    os.write(fd, b'\x1b[27u\x1b[27u')  # editor -> task view -> board


def check(binary, root):
    mac, linux = root / 'mac', root / 'linux'
    config = root / 'config/crossoff/config.toml'
    config.parent.mkdir(parents=True)
    env = dict(os.environ, XDG_CONFIG_HOME=str(root / 'config'),
               XDG_DATA_HOME=str(root / 'data'), TERM='xterm-256color')
    seed = json.loads((Path(__file__).parents[1] / 'demo/seed.json').read_text())
    seed['tasks'] = seed['tasks'][:1]
    seed['tasks'][0]['title'] = 'SharedProbe'
    source = root / 'data/crossoff/data.json'
    source.parent.mkdir(parents=True)
    source.write_text(json.dumps(seed))
    subprocess.run([binary, '--init-journal', mac], env=env, check=True)
    shutil.copytree(mac, linux)
    base = (mac / 'board.json').read_bytes()
    config.write_text(f'storage = "journal"\ndata_dir = "{mac}"\n')
    with terminal(binary, env) as fd:
        wait_for(fd, b'SharedProbe')
        os.write(fd, b'nLaptopOnly\x13')  # new task, Ctrl+S
        leave_saved_task(fd)
    incoming, = (mac / 'events').glob('*.json')
    config.write_text(f'storage = "journal"\ndata_dir = "{linux}"\n')
    with terminal(binary, env) as fd:
        wait_for(fd, b'SharedProbe')
        assert not (linux / 'events').exists()
        os.write(fd, b'p')  # edit while ownCloud is stopped
        deadline = time.monotonic() + 3
        while not list((linux / 'events').glob('*.json')):
            assert time.monotonic() < deadline, 'priority change not saved'
            time.sleep(0.02)
        shutil.copy2(incoming, linux / 'events' / incoming.name)
        wait_for(fd, b'LaptopOnly')  # live refresh, no restart
    local, = [p for p in (linux / 'events').glob('*.json') if p.name != incoming.name]
    assert 'Priority' in local.read_text()
    assert (linux / 'events' / incoming.name).read_bytes() == incoming.read_bytes()
    assert (linux / 'board.json').read_bytes() == base
    assert (mac / 'board.json').read_bytes() == base


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as directory:
        check(sys.argv[1], Path(directory))
