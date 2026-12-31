"""Run real CLI and terminal app against isolated replica directories.

Usage: python3 -B tests/shared_pty.py target/debug/crossoff
"""
import json
import os
import select
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

from journal_pty import leave_saved_task, terminal
from mouse_pty import wait_for

REPO = Path(__file__).resolve().parents[1]
SEED = REPO / 'demo/seed.json'


def profile(root):
    root.mkdir()
    return dict(os.environ, HOME=str(root), XDG_CONFIG_HOME=str(root / 'config'),
                XDG_DATA_HOME=str(root / 'data'), XDG_STATE_HOME=str(root / 'state'),
                TERM='xterm-256color')


def legacy(env):
    return Path(env['XDG_DATA_HOME']) / 'crossoff'


def state(env):
    return Path(env['XDG_STATE_HOME']) / 'crossoff'


def config(env, contents):
    path = Path(env['XDG_CONFIG_HOME']) / 'crossoff/config.toml'
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(contents)
    return path


def setup(env, raw):
    source = legacy(env) / 'data.json'
    source.parent.mkdir(parents=True, exist_ok=True)
    source.write_bytes(raw)
    return source


def call(binary, env, *args, error=None):
    p = subprocess.run([binary, *map(str, args)], env=env, text=True, capture_output=True, timeout=10)
    if error is None:
        assert p.returncode == 0, (args, p.stdout, p.stderr)
    else:
        assert p.returncode != 0 and error in p.stderr, (args, p.stdout, p.stderr)
    return p.stdout


def slot_versions(path):
    return {(slot, slot.stat().st_mtime_ns) for slot in path.glob('writers/*/*.json')}


def wait_slot(path, fd, previous=frozenset()):
    deadline = time.monotonic() + 5
    output = bytearray()
    while not (slot_versions(path) - previous):
        assert time.monotonic() < deadline, f'offline save not published: {output[-2000:]!r}'
        # PTY writes block if the app renders a full frame and nobody reads it.
        if select.select([fd], [], [], 0.05)[0]:
            output.extend(os.read(fd, 65536))


def legacy_releases(binary, root):
    for tag in ('v0.1.0', 'v0.1.6', 'v0.2.5', 'v0.3.2', 'v0.5.0'):
        env = profile(root / tag)
        raw = subprocess.check_output(['git', 'show', f'{tag}:demo/seed.json'], cwd=REPO)
        source = setup(env, raw)
        target = root / f'{tag}-shared'
        if tag == 'v0.1.6':
            moved = source.with_name('custom.json')
            source.rename(moved)
            source = moved
            config(env, f'data_dir = {json.dumps(str(source))}\n')
        if tag == 'v0.5.0':
            with terminal(binary, env) as fd:
                wait_for(fd, b'Polish')
            assert list(source.parent.iterdir()) == [source] and source.read_bytes() == raw
        call(binary, env, 'migrate', '--dry-run', target)
        assert not target.exists() and not state(env).exists()
        call(binary, env, 'migrate', target)
        assert source.read_bytes() == raw
        assert json.loads((target / 'board.json').read_bytes())['data'] == json.loads(raw)
        p = json.loads((state(env) / 'active.json').read_bytes())
        assert (Path(p['backup']) / 'files' / source.name).read_bytes() == raw
        assert 'Backup: verified' in call(binary, env, 'doctor')
        call(binary, env, 'rollback')
        assert not (state(env) / 'active.json').exists()
        assert source.read_bytes() == raw


def object_store_and_failures(binary, root):
    env = profile(root / 'objects')
    seed = json.loads(SEED.read_text())
    folder = legacy(env)
    for name in ('tasks', 'labels', 'tombstones'):
        (folder / name).mkdir(parents=True)
    (folder / 'store.json').write_text('{"version":1}')
    (folder / 'data.json.migrated-backup').write_text('{"different":true}')
    target = root / 'objects-shared'
    snapshot = {}
    for name in ('tasks', 'labels'):
        for item in seed[name]:
            path = folder / name / (item['id'] + '.json')
            path.write_text(json.dumps(item))
            snapshot[path] = path.read_bytes()
    dead = {'task_id': seed['tasks'][0]['id'], 'deleted_at': '2020-01-01T00:00:00Z'}
    marker = folder / 'tombstones' / (dead['task_id'] + '.json')
    marker.write_text(json.dumps(dead))
    conflict = folder / 'tasks' / 'duplicate (conflicted copy 2026-01-01).json'
    conflict.write_text(json.dumps(seed['tasks'][0]))
    call(binary, env, 'migrate', '--dry-run', error='conflict copy')
    assert not state(env).exists()
    conflict.unlink()
    call(binary, env, 'migrate', folder / 'nested', error='paths overlap')
    call(binary, env, 'migrate', target)
    board = json.loads((target / 'board.json').read_bytes())
    assert board['tombstones'] == [dead]
    assert len(board['data']['tasks']) == len(seed['tasks'])
    assert all(p.read_bytes() == raw for p, raw in snapshot.items())
    call(binary, env, 'export', root / 'export')
    exported = json.loads((root / 'export/legacy/data.json').read_bytes())
    assert dead['task_id'] not in {t['id'] for t in exported['tasks']}
    # Detect older programs writing after cutover, even if raw values remain equal.
    marker.write_text(json.dumps(dead, indent=2))
    assert 'drift detected' in call(binary, env, 'doctor')
    call(binary, env, 'rollback', error='legacy source changed')
    assert (state(env) / 'active.json').exists()
    missing = profile(root / 'incomplete')
    (legacy(missing) / 'tasks').mkdir(parents=True)
    call(binary, missing, 'migrate', '--dry-run', error='incomplete object store')
    backup = profile(root / 'backup-only')
    folder = legacy(backup)
    folder.mkdir(parents=True)
    (folder / 'data.json.bak').write_bytes(SEED.read_bytes())
    call(binary, backup, 'migrate', '--dry-run', error='source data.json missing')
    target = root / 'backup-recovery'
    call(binary, backup, 'migrate', target, '--from-backup')
    assert not (folder / 'data.json').exists()
    assert json.loads((target / 'board.json').read_bytes())['data'] == json.loads(SEED.read_bytes())


def replicas(binary, root):
    mac, linux = profile(root / 'mac'), profile(root / 'linux')
    seed = json.loads(SEED.read_text())
    seed['tasks'] = seed['tasks'][:1]
    seed['tasks'][0]['title'] = 'SharedProbe'
    seed['tasks'][0]['pinned'] = False
    seed['tasks'][0]['position'] = None
    seed['tasks'][0]['unknown'] = {'custom': 'keep me'}
    raw = json.dumps(seed).encode()
    source = setup(mac, raw)
    other = setup(linux, raw)
    a, b = root / 'share-mac', root / 'share-linux'
    with terminal(binary, mac) as fd:
        wait_for(fd, b'SharedProbe')
    assert list(source.parent.iterdir()) == [source] and source.read_bytes() == raw
    call(binary, mac, 'migrate', a)
    shutil.copytree(a, b)
    other.write_text('{"tasks":[],"labels":[]}')
    call(binary, linux, 'join', b, error='local board differs')
    assert not state(linux).exists()
    other.write_bytes(raw)
    call(binary, linux, 'join', b)
    assert 'Already joined' in call(binary, linux, 'join', b)
    m = json.loads((state(mac) / 'active.json').read_bytes())
    l = json.loads((state(linux) / 'active.json').read_bytes())
    assert m['board'] == l['board'] and m['writer'] != l['writer']
    with terminal(binary, mac) as fd:
        wait_for(fd, b'SharedProbe')
        os.write(fd, b'e' + b'\x7f' * len('SharedProbe') + b'MacProbe\x13')
        wait_slot(a, fd)
        leave_saved_task(fd)
        os.write(fd, b'nLaptopOnly\x13')
        leave_saved_task(fd)
    with terminal(binary, linux) as fd:
        wait_for(fd, b'SharedProbe')
        assert not (b / 'writers').exists()
        os.write(fd, b'p')
        wait_slot(b, fd)
        previous = slot_versions(b)
        os.write(fd, b'e' + b'\x7f' * len('SharedProbe') + b'LinuxProbe\x13')
        wait_slot(b, fd, previous)
        leave_saved_task(fd)
        shutil.copytree(a / 'writers', b / 'writers', dirs_exist_ok=True)
        wait_for(fd, b'LaptopOnly')
    shutil.copytree(b / 'writers', a / 'writers', dirs_exist_ok=True)
    call(binary, mac, 'rollback', error='shared board has changes')
    call(binary, mac, 'export', root / 'not-exported', error='resolve alternatives')
    choices = call(binary, mac, 'conflicts')
    assert '"LinuxProbe"' in choices and '"MacProbe"' in choices, choices
    wanted = next(line.split() for line in choices.splitlines() if '"MacProbe"' in line)
    call(binary, mac, 'resolve', wanted[0], wanted[1])
    assert '0 unresolved fields' in call(binary, mac, 'conflicts')
    shutil.copytree(a / 'writers', b / 'writers', dirs_exist_ok=True)
    roll = root / 'rollover-mac'
    call(binary, mac, 'rollover', roll)
    replacement = root / 'rollover-linux'
    shutil.copytree(roll, replacement)
    call(binary, linux, 'join', replacement, '--replace')
    fresh = json.loads((roll / 'board.json').read_bytes())
    tasks = {t['title']: t for t in fresh['data']['tasks']}
    assert tasks['MacProbe']['pinned'] and tasks['MacProbe']['unknown'] == {'custom': 'keep me'}
    assert 'LaptopOnly' in tasks
    assert fresh['id'] != m['board'] and fresh['predecessor']['board'] == m['board']
    call(binary, linux, 'rollback', '--export', root / 'rollback-export')
    assert other.read_bytes() == source.read_bytes() == raw
    exported = json.loads((root / 'rollback-export/legacy/data.json').read_bytes())
    assert {t['title'] for t in exported['tasks']} == {'MacProbe', 'LaptopOnly'}
    assert exported['projects'] == seed['projects']
    # Unavailable shared folder: use the same local board, not the legacy one.
    a.rename(root / 'old-share-mac')
    roll.rename(root / 'offline-rollover')
    with terminal(binary, mac) as fd:
        wait_for(fd, b'LaptopOnly')
        os.write(fd, b'nOfflineQueued\x13')
        leave_saved_task(fd)
    call(binary, mac, 'recover', root / 'recovery')
    recovered = json.loads((root / 'recovery/legacy/data.json').read_bytes())
    assert 'OfflineQueued' in {task['title'] for task in recovered['tasks']}
    (root / 'offline-rollover').rename(roll)
    with terminal(binary, mac) as fd:
        wait_for(fd, b'OfflineQueued')
    assert list(roll.glob('writers/*/*.json'))


if __name__ == '__main__':
    binary = str(Path(sys.argv[1]).resolve())
    with tempfile.TemporaryDirectory() as path:
        root = Path(path)
        legacy_releases(binary, root)
        object_store_and_failures(binary, root)
        replicas(binary, root)
    print('Shared storage acceptance checks passed')
