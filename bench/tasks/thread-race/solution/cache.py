"""A bounded, in-memory least-recently-used cache for worker threads."""

from collections import OrderedDict
from threading import Lock


class LRUCache:
    def __init__(self, capacity):
        if capacity <= 0:
            raise ValueError("capacity must be positive")
        self._capacity = capacity
        self._entries = OrderedDict()
        self._lock = Lock()

    def get(self, key, default=None):
        """Return a value and mark it recent, or default if absent."""
        with self._lock:
            if key not in self._entries:
                return default
            value = self._entries.pop(key)
            self._entries[key] = value
            return value

    def put(self, key, value):
        """Insert or replace a value, evicting the oldest if necessary."""
        with self._lock:
            if key in self._entries:
                self._entries.pop(key)
            self._entries[key] = value
            if len(self._entries) > self._capacity:
                self._entries.popitem(last=False)

    def __len__(self):
        with self._lock:
            return len(self._entries)
