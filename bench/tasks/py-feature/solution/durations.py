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
    import re

    scales = {"d": 86400, "h": 3600, "m": 60, "s": 1}
    rest = s.strip()
    if not rest:
        raise ValueError("empty duration")
    total = 0
    previous = float("inf")
    while rest:
        match = re.match(r"([0-9]+)([dhms])", rest)
        if match is None:
            raise ValueError("invalid duration")
        number, unit = match.groups()
        scale = scales[unit]
        if scale >= previous:
            raise ValueError("units must be unique and descending")
        total += int(number) * scale
        previous = scale
        rest = rest[match.end():].lstrip()
    return total
