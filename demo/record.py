"""Capture the real terminal UI for demo/render.sh using disposable task data."""
import datetime as dt
import errno
import fcntl
import json
import os
from pathlib import Path
import pty
import select
import struct
import tempfile
import termios
import time


def record(root):
    data = root / 'data/crossoff/data.json'
    data.parent.mkdir(parents=True)
    seed = json.loads(Path('demo/seed.json').read_text())
    tasks = seed['tasks']
    tasks[0]['due_date'] = dt.date.today().isoformat()
    tasks[1]['due_date'] = (dt.date.today() + dt.timedelta(days=1)).isoformat()
    tasks[3]['done_at'] = (dt.datetime.now(dt.timezone.utc) - dt.timedelta(minutes=18)).isoformat()
    data.write_text(json.dumps(seed))
    cols, rows = os.get_terminal_size()
    pid, fd = pty.fork()
    if pid == 0:
        fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', rows, cols, 0, 0))
        os.execve('target/release/crossoff', ['crossoff'], dict(os.environ,
                  XDG_CONFIG_HOME=str(root / 'config'), XDG_DATA_HOME=str(root / 'data')))

    def show(seconds):
        end = time.monotonic() + seconds
        while time.monotonic() < end and select.select([fd], [], [], max(0, end-time.monotonic()))[0]:
            try:
                output = os.read(fd, 65536)
            except OSError as error:
                if error.errno == errno.EIO:
                    return
                raise
            if not output:
                return
            os.write(1, output)

    def send(keys, delay):
        os.write(fd, keys.encode())
        show(delay)

    def drag(start, end):
        send(f'\033[<0;{start};9M', 0.1)
        for i in range(1, 37):
            t = i / 36
            progress = t * t * (3 - 2 * t)
            x = round(start + (end - start) * progress)
            y = 9 + round(16 * progress * (1 - progress))
            send(f'\033[<32;{x};{y}M', 1 / 30)
        send(f'\033[<0;{end};9m', 1.2)

    middle = cols // 2
    show(2)
    send('t', 1.2)
    drag(cols // 6, middle)
    send(f'\033[<0;{middle};9M\033[<0;{middle};9m' * 2, 1.5)
    send('\x1b[Z\r', 0.9)  # Shift-Tab to Checklist, then open it
    send('\x1b[B ', 1)
    send('\x1b', 0.7)
    send('\x13', 1)
    drag(middle, cols * 5 // 6)
    show(3)
    send('q', 0.5)
    os.close(fd)
    os.waitpid(pid, 0)


with tempfile.TemporaryDirectory() as directory:
    record(Path(directory))
