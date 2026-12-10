# Fieldnotes

A small offline-friendly client for downloading field observations as JSON.
The command layer uses a transport supplied by the caller; the storage layer
writes snapshots atomically. Retry behavior is handled by the HTTP adapter.
