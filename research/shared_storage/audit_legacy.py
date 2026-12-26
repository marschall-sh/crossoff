"""Audit the experimental --init-journal on disposable tagged demo boards.

Run from a full checkout after cargo build --locked. Never uses the real config.
This reports differences rather than treating legacy fallback defaults as losses.
"""
import json
import os
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]


def differences(old, new, path=''):
    if isinstance(old, dict) and isinstance(new, dict):
        for k, v in old.items():
            child = f'{path}.{k}' if path else k
            if k not in new:
                yield child
            else:
                yield from differences(v, new[k], child)
    elif isinstance(old, list) and isinstance(new, list):
        if len(old) != len(new):
            yield path + '.length'
        for a, b in zip(old, new):
            yield from differences(a, b, path + '[]')
    elif type(old) != type(new) or old != new:
        yield path


def audit(tag):
    raw = subprocess.check_output(['git', 'show', f'{tag}:demo/seed.json'], cwd=ROOT)
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp)
        config = base / 'config/crossoff/config.toml'
        config.parent.mkdir(parents=True)
        config.write_text('storage = "single-file"\n')
        source = base / 'data/crossoff/data.json'
        source.parent.mkdir(parents=True)
        source.write_bytes(raw)
        env = dict(os.environ, HOME=tmp, XDG_CONFIG_HOME=str(base / 'config'),
                   XDG_DATA_HOME=str(base / 'data'), XDG_STATE_HOME=str(base / 'state'))
        target = base / 'new'
        subprocess.run([ROOT / 'target/debug/crossoff', '--init-journal', target],
                       cwd=tmp, env=env, check=True, stdout=subprocess.DEVNULL)
        assert source.read_bytes() == raw
        old = json.loads(raw)
        new = json.loads((target / 'board.json').read_bytes())['data']
        lost = sorted(set(differences(old, new)))
        print(tag, len(old.get('projects', [])), len(old['tasks']), len(new['tasks']), lost)


if __name__ == '__main__':
    print('tag projects old_tasks new_tasks missing_or_changed_fields')
    for tag in ('v0.1.0', 'v0.1.6', 'v0.2.5', 'v0.3.2', 'v0.5.0'):
        audit(tag)
