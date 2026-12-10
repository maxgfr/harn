"""A bounded, in-memory least-recently-used cache for worker threads."""

from collections import OrderedDict


class LRUCache:
    def __init__(self, capacity):
        if capacity <= 0:
            raise ValueError("capacity must be positive")
        self._capacity = capacity
        self._entries = OrderedDict()

    def get(self, key, default=None):
        """Return a value and mark it recent, or default if absent."""
        if key not in self._entries:
            return default
        value = self._entries.pop(key)
        self._entries[key] = value
        return value

    def put(self, key, value):
        """Insert or replace a value, evicting the oldest if necessary."""
        if key in self._entries:
            self._entries.pop(key)
        self._entries[key] = value
        if len(self._entries) > self._capacity:
            self._entries.popitem(last=False)

    def __len__(self):
        return len(self._entries)
