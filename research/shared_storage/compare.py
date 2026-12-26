"""Disposable storage model, not an app backend. Standard library, no user data.

Run: python3 -B research/shared_storage/compare.py
"""
import argparse
from collections import defaultdict
import json
from pathlib import Path
from random import Random
from statistics import median
from tempfile import TemporaryDirectory
from time import perf_counter
from uuid import UUID

BOARD = 'b0000000-0000-4000-8000-000000000000'
WRITERS = [str(UUID(int=n, version=4)) for n in (1, 2)]
SEGMENT = 64
CHECKPOINT = 8 * SEGMENT


def encode(value):
    return json.dumps(value, separators=(',', ':'), ensure_ascii=False).encode()


def key(record):
    return record['task'], record['field']


def edit(writer, seq, task, field, value, observed):
    # Only knowledge about this specific register, not the writer's board-wide
    # high water. A missing shard is not evidence that an edit was observed.
    seen = {}
    for r in observed:
        assert key(r) == (task, field)
        for w, n in [*r['seen'].items(), (r['writer'], r['seq'])]:
            seen[w] = max(seen.get(w, 0), n)
    seen.pop(writer, None)  # exclusive writer; self-order is implicit
    return dict(writer=writer, seq=seq, task=task, field=field, value=value, seen=seen)


def merge(records):
    """Keep every concurrent alternative. One sequence number per record here."""
    latest, dots = {}, {}
    for r in records:
        dot = r['writer'], r['seq']
        if dots.setdefault(dot, r) != r:
            raise ValueError('forked writer')
        slot = key(r), r['writer']
        if slot not in latest or latest[slot]['seq'] < r['seq']:
            latest[slot] = r
    result = defaultdict(dict)
    for (k, w), r in latest.items():
        result[k][w] = r
    for alternatives in result.values():
        covered = set()
        for r in alternatives.values():
            for w, seq in r['seen'].items():
                if w in alternatives and seq >= alternatives[w]['seq']:
                    covered.add(w)
        for w in covered:
            del alternatives[w]
        if not alternatives:
            raise ValueError('causal cycle')
    return dict(result)


def project(records):
    values = merge(records)
    deleted = {task for task, field in values if field == 'deleted'}
    return {k: v for k, v in values.items() if k[0] not in deleted}


def workload(count, growth=False, years=1):
    """Thirty one-register edits/day. Writers switch every 15 edits."""
    rng = Random(42)
    def uid():
        return str(UUID(int=rng.getrandbits(128), version=4))
    tasks = [uid() for _ in range(count)]
    seed = json.loads((Path(__file__).resolve().parents[2] / 'demo/seed.json').read_text())
    heads, seq = {}, defaultdict(int)
    for i in range(years * 365 * 30):
        writer = WRITERS[(i // 15) % 2]
        seq[writer] += 1
        task = rng.choice(tasks)
        field, value = rng.choice([
            ('title', f'Prepare release notes {i}'),
            ('description', f'Follow up after review {i}. ' * 4),
            ('lane', ['Todo' if i % 2 else 'Inbox', None]),
            ('due', f'2027-01-{i % 28 + 1:02}'),
            ('priority', [bool(i % 2), i % 20]),
        ])
        if growth and i % 6 == 0:
            task = uid()
            tasks.append(task)
            example = dict(seed['tasks'][1], id=task, title=f'New task {i}')
            example.pop('project_id')
            field, value = 'create', example
        elif growth and i % 6 == 3:
            tasks.remove(task)
            field, value = 'deleted', True
        k = task, field
        record = edit(writer, seq[writer], task, field, value, [heads[k]] if k in heads else [])
        heads[k] = record
        yield record


def pack(writer, kind, number, rows):
    header = encode(dict(board=BOARD, writer=writer, kind=kind, number=number))
    return header[:-1] + b',"rows":[' + b','.join(rows) + b']}'


def unpack(data, owner):
    obj = json.loads(data)
    if obj['board'] != BOARD or obj['writer'] != owner:
        raise ValueError('foreign board or writer')
    return [dict(row, writer=owner) for row in obj['rows']]


def simulate(records, shards):
    """shards=0: segmented log. Positive: N sparse state buckets/writer.

    Return final files, cumulative logical bytes published, pre-GC file count.
    GC assumes immediate durable acknowledgement of each checkpoint by all peers.
    """
    latest, segments = defaultdict(dict), defaultdict(list)
    files, published, retired = {}, 0, 0
    for record in records:
        row = dict(record)
        writer = row.pop('writer')
        seq = row['seq']
        raw = encode(row)
        if shards:
            bucket = int(row['task'][:2], 16) % shards
            current = latest[writer, bucket]
            current[key(row)] = raw
            blob = pack(writer, 'state', bucket, current.values())
            files[writer, 'state', bucket] = blob
        else:
            latest[writer, 0][key(row)] = raw
            segment = (seq - 1) // SEGMENT
            segments[writer].append(raw)
            blob = pack(writer, 'segment', segment, segments[writer])
            files[writer, 'segment', segment] = blob
            if seq % SEGMENT == 0:
                segments[writer].clear()
            if seq % CHECKPOINT == 0:
                snapshot = pack(writer, 'snapshot', seq, latest[writer, 0].values())
                published += len(snapshot)
                for name in list(files):
                    if name[0] == writer:
                        del files[name]
                        retired += 1
                files[writer, 'snapshot', seq] = snapshot
        published += len(blob)
    return files, published, len(files) + retired


def measure(files, expected):
    # Warm local parse/merge cost, not Rust application latency or real sync time.
    with TemporaryDirectory() as root:
        for (writer, kind, number), data in files.items():
            (Path(root) / f'{writer}.{kind}.{number}.json').write_bytes(data)
        samples = []
        for _ in range(7):
            start = perf_counter()
            rows = []
            for p in Path(root).iterdir():
                rows.extend(unpack(p.read_bytes(), p.name.split('.')[0]))
            actual = merge(rows)
            samples.append((perf_counter() - start) * 1000)
            assert actual == expected, 'layout lost an edit'
        return median(samples)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--long', action='store_true', help='five years of churn only')
    args = parser.parse_args()
    cases = [('small', 100, False), ('large', 1000, False), ('churn', 100, True)]
    layouts = (0, 1, 16, 64, 256)
    if args.long:
        cases = [('churn5y', 100, True)]
        layouts = (0, 64, 256)
    print('workload layout files no_gc stored_KiB published_MiB warm_ms')
    for name, count, growth in cases:
        records = list(workload(count, growth, years=5 if args.long else 1))
        expected = merge(records)
        for shards in layouts:
            files, size, no_gc = simulate(records, shards)
            elapsed = measure(files, expected)
            stored = sum(map(len, files.values()))
            print(name, shards or 'log', len(files), no_gc, f'{stored/1024:.1f}',
                  f'{size/2**20:.1f}', f'{elapsed:.2f}', flush=True)


if __name__ == '__main__':
    main()
