import unittest
from pagination import paginate


class PaginationTests(unittest.TestCase):
    def test_first_page(self):
        page = paginate(list(range(8)), 1, 3)
        self.assertEqual(page.items, [0, 1, 2])
        self.assertEqual(page.total_pages, 3)
        self.assertTrue(page.has_next)

    def test_last_page(self):
        page = paginate(list(range(8)), 3, 3)
        self.assertEqual(page.items, [6, 7])
        self.assertFalse(page.has_next)

    def test_invalid_size(self):
        with self.assertRaises(ValueError):
            paginate([1], 1, 0)


if __name__ == "__main__":
    unittest.main()
