"""Human-readable duration parsing."""


def parse_duration(s: str) -> int:
    """Return the duration in whole seconds.

    A duration contains one or more nonnegative ASCII integer/unit pairs.
    Units are lowercase d, h, m and s (86400, 3600, 60 and 1 seconds).
    Each unit may occur at most once, in descending order of magnitude.
    Adjacent pairs may be joined directly or separated by whitespace;
    leading and trailing whitespace is allowed, but whitespace between
    an integer and its unit is not. Zero and leading zeros are allowed.

    Examples: "1h30m", "45s", "2d", "1h 5m 10s".
    Raise ValueError for an empty string or any malformed duration, including
    unknown units, repeated or unordered units, signs, decimals or extra text.
    """
    raise NotImplementedError
