import unittest

from wp2apps.play import unwrap


class UnwrapTest(unittest.TestCase):
    def test_credit_seq_past_u16(self):
        self.assertEqual(unwrap(65535, 0), 65536)
        self.assertEqual(unwrap(70000, 70004 & 0xFFFF), 70004)
        self.assertEqual(unwrap(70000, 69990 & 0xFFFF), 69990)
        self.assertEqual(unwrap(0, 8), 8)


if __name__ == "__main__":
    unittest.main()
