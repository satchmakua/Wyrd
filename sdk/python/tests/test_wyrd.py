"""Which `wyrd` a session runs, and what it says when there is none."""

import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import weft  # noqa: E402


class FindWyrdTest(unittest.TestCase):
    def test_given_then_wyrd_then_the_wheels_own_then_path(self):
        find = weft._find_wyrd

        def wheels():
            return os.path.join("env", "Scripts", "wyrd.exe")

        def no_wheel():
            return None

        environ = {"WYRD": os.path.join("built", "wyrd")}
        self.assertEqual(find("given", environ, wheels), "given")
        self.assertEqual(find(None, environ, wheels), os.path.join("built", "wyrd"))
        self.assertEqual(find(None, {}, wheels), os.path.join("env", "Scripts", "wyrd.exe"))
        self.assertEqual(find(None, {}, no_wheel), "wyrd")

    def test_a_checkout_on_the_path_runs_no_wheels_binary(self):
        # These tests import the SDK from its source folder, which no wheel installed, so
        # a `wyrd` some installed wheel left behind is not this SDK's to run.
        self.assertIsNone(weft._bundled())

    def test_a_session_with_no_wyrd_says_how_to_get_one(self):
        missing = os.path.join(os.path.dirname(os.path.abspath(__file__)), "no-such-wyrd")
        with self.assertRaises(weft.WeftError) as raised:
            weft.Session(wyrd=missing)
        said = str(raised.exception)
        self.assertIn("could not start", said)
        self.assertIn("wyrd-weft wheel built for this platform", said)


if __name__ == "__main__":
    unittest.main()
