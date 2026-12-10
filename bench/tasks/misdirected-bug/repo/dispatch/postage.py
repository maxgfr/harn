from .units import to_grams


def postage_cents(parcel):
    """Flat rates for up to 500 g, up to 2 kg, and heavier parcels."""
    grams = to_grams(parcel.weight, parcel.unit)
    if grams <= 500:
        return 250
    if grams <= 2000:
        return 500
    return 800
