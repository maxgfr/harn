"""Convert weights to the canonical storage unit (grams)."""

def to_grams(amount: float, unit: str) -> float:
    """Convert g, kg or mg to grams; reject negative weights."""
    if amount < 0:
        raise ValueError("negative weight")
    factors = {"g": 1, "kg": 1000, "mg": 0.001}
    if unit not in factors:
        raise ValueError(f"unknown weight unit: {unit}")
    return amount * factors[unit]


def to_kilograms(amount: float, unit: str) -> float:
    return to_grams(amount, unit) / 1000
