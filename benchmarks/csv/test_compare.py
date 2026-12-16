import tempfile
import unittest
from pathlib import Path

if __package__:
    from .compare import generate, round_trip
else:
    from compare import generate, round_trip


class ComparisonTest(unittest.TestCase):
    def test_workload_contains_escaped_quotes_and_round_trips(self):
        with tempfile.TemporaryDirectory() as folder:
            source = Path(folder) / "source.csv"
            output = Path(folder) / "output.csv"
            generate(source, 100)
            round_trip(source, output)
            self.assertEqual(output.read_bytes(), source.read_bytes())
            self.assertIn(b'""', source.read_bytes())
            self.assertIn(b'\r\n', source.read_bytes())
