from .weights import gross_weight


def summarize(parcels):
    return {"count": len(parcels), "grams": gross_weight(parcels)}
