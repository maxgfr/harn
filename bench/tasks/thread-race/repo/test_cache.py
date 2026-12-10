from concurrent.futures import ThreadPoolExecutor
from threading import Barrier
import unittest

from cache import LRUCache


class CacheTests(unittest.TestCase):
    def test_eviction_and_recency(self):
        cache = LRUCache(2)
        cache.put("a", 1)
        cache.put("b", 2)
        self.assertEqual(cache.get("a"), 1)
        self.assertIsNone(cache.put("c", 3))
        self.assertEqual(cache.get("b", "missing"), "missing")
        self.assertEqual(cache.get("c"), 3)
        self.assertEqual(len(cache), 2)

    def test_workers(self):
        cache = LRUCache(32)
        start = Barrier(8, timeout=5)

        def worker(i):
            start.wait()
            for n in range(1200):
                cache.put(i, n)
                self.assertEqual(cache.get(i), n)
                cache.get("shared", "empty")

        cache.put("shared", 1)
        with ThreadPoolExecutor(max_workers=8) as pool:
            list(pool.map(worker, range(8)))
        self.assertEqual(len(cache), 9)

    def test_invalid_capacity(self):
        with self.assertRaises(ValueError):
            LRUCache(0)
