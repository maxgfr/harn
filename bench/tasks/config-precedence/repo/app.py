"""Command-line entry point for the local mirror utility."""

import argparse
from pathlib import Path
from mirror.settings import load_settings


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--config", type=Path, default=Path("mirror.ini"))
    commands = parser.add_subparsers(dest="command", required=True)
    sync = commands.add_parser("sync")
    sync.add_argument("--timeout", type=int, default=None)
    args = parser.parse_args(argv)
    settings = load_settings(args.config, args.timeout)
    print(f"Sync timeout: {settings.timeout} seconds")


if __name__ == "__main__":
    main()
