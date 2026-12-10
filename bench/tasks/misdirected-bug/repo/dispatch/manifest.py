from .models import Parcel


def parse_manifest(rows):
    """Load parcels from decoded manifest records."""
    return [Parcel(row["label"], float(row["weight"]), row["unit"])
            for row in rows]
