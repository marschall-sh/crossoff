"""Protocol experiments only: no reads of the local crossoff profile."""
from itertools import permutations
from random import Random
import unittest

from compare import (CHECKPOINT, WRITERS, edit, encode, key, merge, pack, project,
                     simulate, unpack)

A, B = WRITERS


def contents(files):
    return [r for (w, _, _), blob in files.items() for r in unpack(blob, w)]


class SyncTests(unittest.TestCase):
    def test_incomplete_replica_does_not_infer_observation_from_high_seq(self):
        missing = edit(A, 1, '01', 'title', 'laptop', [])
        arrived = edit(A, 2, '02', 'title', 'something else', [])
        offline = edit(B, 1, '01', 'title', 'linux', [])
        current = merge([arrived, offline, missing])
        self.assertEqual(set(current['01', 'title']), {A, B})
        resolved = edit(B, 2, '01', 'title', 'both', current['01', 'title'].values())
        for order in permutations([missing, arrived, offline, resolved]):
            self.assertEqual(merge(order)['01', 'title'], {B: resolved})

    def test_deletion_is_not_a_blank_value(self):
        removed = edit(A, 1, '01', 'deleted', True, [])
        offline = edit(B, 9000, '01', 'title', 'late edit', [])
        for order in permutations([removed, offline]):
            self.assertFalse(project(order))
            self.assertIn(('01', 'title'), merge(order))  # recovery still possible

    def test_conflicting_dot_and_foreign_writer_rejected(self):
        r = edit(A, 1, '01', 'title', 'mac', [])
        with self.assertRaises(ValueError):
            merge([r, dict(r, value='cloned machine')])
        with self.assertRaises(ValueError):
            unpack(pack(A, 'state', 1, []), B)
        with self.assertRaises(ValueError):
            unpack(encode(dict(board='another board', writer=A, rows=[])), A)

    def test_long_absence_and_checkpoint_reordering(self):
        history = []
        for i in range(CHECKPOINT * 3 + 1):
            history.append(edit(A, i+1, '01', 'title', str(i), history[-1:]))
        late = edit(B, 1, '01', 'due', '2030-01-02', [])
        for layout in (0, 1, 256):
            stale = contents(simulate(history[:12], layout)[0])
            latest = contents(simulate(history, layout)[0])
            expected = merge(history + [late])
            self.assertEqual(merge(latest + stale + [late] + latest), expected)
            self.assertEqual(merge([late] + stale + latest), expected)

    def test_random_partitions_duplicate_and_delayed_delivery(self):
        for trial in range(250):
            rng = Random(trial)
            authored = {w: [] for w in WRITERS}
            cache = {w: [] for w in WRITERS}
            delayed = {layout: [] for layout in (0, 1, 256)}
            for i in range(60):
                w, peer = rng.sample(WRITERS, 2)
                task = rng.choice(['01', '41', '81', 'c1'])
                field = rng.choice(['title', 'lane', 'due', 'description'])
                if rng.randrange(5) == 0:
                    cache[w].extend(rng.sample(authored[peer], rng.randrange(len(authored[peer])+1)))
                prior = [r for r in authored[w] + cache[w] if key(r) == (task, field)]
                authored[w].append(edit(w, len(authored[w])+1, task, field, i, prior))
                if i % 9 == 0:
                    for layout in delayed:
                        delayed[layout].extend(simulate(authored[w], layout)[0].items())
            original = authored[A] + authored[B]
            expected = merge(original)
            for layout, old in delayed.items():
                files = list(simulate(original, layout)[0].items())
                # Deliver all current files plus duplicate and superseded blobs.
                delivery = files + files + old
                rng.shuffle(delivery)
                rows = [r for (w, _, _), blob in delivery for r in unpack(blob, w)]
                self.assertEqual(merge(rows), expected, (trial, layout))


if __name__ == '__main__':
    unittest.main()
