import unittest

from dispatch.manifest import parse_manifest
from dispatch.report import render_report


class ReportTests(unittest.TestCase):
    def test_mixed_metric_manifest(self):
        parcels = parse_manifest([
            {"label": "A", "weight": "1.2", "unit": "kg"},
            {"label": "B", "weight": "350", "unit": "g"},
        ])
        self.assertEqual(render_report(parcels, 1550), "2 parcels | 1550 g")

    def test_gram_manifest(self):
        parcels = parse_manifest([{"label": "A", "weight": "250", "unit": "g"}])
        self.assertEqual(render_report(parcels, 250), "1 parcels | 250 g")

    def test_rejects_inconsistent_manifest(self):
        with self.assertRaises(ValueError):
            render_report([], 100)
