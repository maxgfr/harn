import configparser
from dataclasses import dataclass
import os

from .defaults import DEFAULT_TIMEOUT


@dataclass(frozen=True)
class Settings:
    timeout: int


def environment_timeout(environ):
    # The older spelling is still supported for deployments migrated from v1.
    raw = environ.get("MIRROR_TIMEOUT")
    if raw is None:
        raw = environ.get("SYNC_WAIT")
    return int(raw) if raw is not None else None


def load_settings(path, cli_timeout=None, environ=None):
    if environ is None:
        environ = os.environ
    config = configparser.ConfigParser()
    config.read(path)
    timeout = config.getint("sync", "timeout", fallback=DEFAULT_TIMEOUT)
    override = environment_timeout(environ)
    if override is not None:
        timeout = override
    if cli_timeout is not None:
        timeout = cli_timeout
    return Settings(timeout)
