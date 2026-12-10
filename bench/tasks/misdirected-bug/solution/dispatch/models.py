from dataclasses import dataclass


@dataclass(frozen=True)
class Parcel:
    label: str
    weight: float
    unit: str
