#!/usr/bin/env bash
set -euo pipefail
cd "$1"
python3 -B -m unittest discover
python3 -B - <<'PY'
import unittest
from dispatch.units import to_grams, to_kilograms
from dispatch.models import Parcel
from dispatch.weights import gross_weight
from dispatch.postage import postage_cents
from dispatch.loading import fits_vehicle
from dispatch.report import render_report


class DispatchChecks(unittest.TestCase):
    def test_conversions(self):
        for amount in (0, 0.001, 0.15, 1, 2.75, 84.25):
            for unit, factor in (("mg", 0.001), ("g", 1), ("kg", 1000)):
                with self.subTest(amount=amount, unit=unit):
                    self.assertAlmostEqual(to_grams(amount, unit), amount * factor)
                    self.assertAlmostEqual(to_kilograms(amount, unit), amount * factor / 1000)
        for args in ((-1, "kg"), (3, "lb")):
            with self.assertRaises(ValueError):
                to_grams(*args)

    def test_other_callers(self):
        parcels = [Parcel("A", 2.4, "kg"), Parcel("B", 50000, "mg")]
        self.assertEqual(gross_weight(parcels), 2450)
        self.assertEqual(postage_cents(parcels[0]), 800)
        self.assertEqual(postage_cents(Parcel("C", 0.75, "kg")), 500)
        self.assertEqual(postage_cents(Parcel("D", 0.5, "kg")), 250)
        self.assertFalse(fits_vehicle(parcels, 2.4))
        self.assertTrue(fits_vehicle(parcels, 2.45))
        self.assertEqual(render_report(parcels, 2450), "2 parcels | 2450 g")
        with self.assertRaises(ValueError):
            render_report(parcels, 290)


unittest.main()
PY
