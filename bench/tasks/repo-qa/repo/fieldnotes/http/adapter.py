from .policy import RETRYABLE_STATUS, delays
from ..settings import DEFAULT_TIMEOUT

def request(transport, url, sleep=lambda _: None):
    pending = iter(delays())
    while True:
        status, body = transport(url, timeout=DEFAULT_TIMEOUT)
        if status == 200:
            return body
        if status not in RETRYABLE_STATUS:
            raise RuntimeError(f"HTTP {status}")
        delay = next(pending, None)
        if delay is None:
            raise RuntimeError(f"HTTP {status}: retry limit reached")
        sleep(delay)
