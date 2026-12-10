#!/usr/bin/env bash
set -euo pipefail
cd "$1"
python3 -B -m unittest discover
python3 -B - <<'PY'
from collections import OrderedDict
from concurrent.futures import ThreadPoolExecutor
import inspect
import threading
import unittest

from cache import LRUCache


class PausedEntries(OrderedDict):
    """Hold a getter just after removal until the competing put has returned.

    A timeout allows a correct serialized implementation to release its lock.
    The outer start barrier and event force the dangerous ordering in the
    original cache, regardless of the interpreter's thread-switch interval.
    """
    def __init__(self, entries, popped, overlap):
        super().__init__(entries)
        self.popped = popped
        self.overlap = overlap

    def pop(self, key, *args):
        result = super().pop(key, *args)
        if threading.current_thread().name == "reader" and key == "shared":
            self.popped.set()
            try:
                self.overlap.wait(timeout=0.1)
            except threading.BrokenBarrierError:
                pass
        return result


class CacheChecks(unittest.TestCase):
    def test_public_api(self):
        signatures = [
            (LRUCache, "(capacity)"),
            (LRUCache.get, "(self, key, default=None)"),
            (LRUCache.put, "(self, key, value)"),
            (LRUCache.__len__, "(self)"),
        ]
        for fn, expected in signatures:
            sig = inspect.signature(fn)
            params = [p.replace(annotation=inspect.Parameter.empty)
                      for p in sig.parameters.values()]
            self.assertEqual(str(sig.replace(parameters=params,
                           return_annotation=inspect.Signature.empty)), expected)
        cache = LRUCache(capacity=2)
        marker = object()
        self.assertIs(cache.get(key="missing", default=marker), marker)
        self.assertIsNone(cache.put(key="a", value=None))
        self.assertIsNone(cache.get("a", marker))
        cache.put("b", 2)
        cache.put("a", 3)
        cache.put("c", 4)
        self.assertIs(cache.get("b", marker), marker)
        self.assertEqual(cache.get("a"), 3)
        self.assertEqual(len(cache), 2)
        for capacity in (0, -1):
            with self.assertRaises(ValueError):
                LRUCache(capacity)

    def test_interleaving(self):
        for trial in range(20):
            with self.subTest(trial=trial):
                cache = LRUCache(3)
                cache.put("shared", "old")
                cache.put("other", 2)
                start = threading.Barrier(2)
                popped = threading.Event()
                overlap = threading.Barrier(2)
                # Instrument the existing backend when available. Alternative
                # implementations still undergo synchronized public-API stress.
                entries = getattr(cache, "_entries", None)
                instrumented = type(entries) is OrderedDict
                if instrumented:
                    cache._entries = PausedEntries(entries, popped, overlap)

                def read():
                    threading.current_thread().name = "reader"
                    start.wait(timeout=3)
                    return cache.get("shared")

                def write():
                    threading.current_thread().name = "writer"
                    start.wait(timeout=3)
                    if instrumented:
                        popped.wait(timeout=0.1)
                    cache.put("shared", "new")
                    try:
                        overlap.wait(timeout=0.1)
                    except threading.BrokenBarrierError:
                        pass

                with ThreadPoolExecutor(max_workers=2) as pool:
                    reader = pool.submit(read)
                    writer = pool.submit(write)
                    self.assertIn(reader.result(timeout=5), ("old", "new"))
                    writer.result(timeout=5)
                self.assertEqual(cache.get("shared"), "new", "lost update")
                self.assertEqual(cache.get("other"), 2)
                self.assertEqual(len(cache), 2)

    def test_synchronized_workers(self):
        for trial in range(20):
            cache = LRUCache(8)
            gate = threading.Barrier(8, timeout=5)

            def worker(i):
                for n in range(40):
                    gate.wait()
                    cache.put(i, (i, n))
                    gate.wait()
                    self.assertEqual(cache.get(i), (i, n))
                    self.assertEqual(len(cache), 8)

            with ThreadPoolExecutor(max_workers=8) as pool:
                list(pool.map(worker, range(8)))


unittest.main()
PY
