from .units import to_grams


def gross_weight(parcels):
    """Total mass in grams, before any packaging allowance."""
    return sum(to_grams(parcel.weight, parcel.unit) for parcel in parcels)
