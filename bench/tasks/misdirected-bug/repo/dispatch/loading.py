from .weights import gross_weight


def fits_vehicle(parcels, capacity_kg):
    return gross_weight(parcels) <= capacity_kg * 1000
