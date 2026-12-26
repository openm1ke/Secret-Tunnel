import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
from fault_lab.leak_witness import response


class Witness(unittest.TestCase):
    def test_only_exact_test_messages_receive_a_reply(self):
        token = b"abcdef123456000000000001"
        self.assertEqual(
            response(token, False, "abcdef123456"), (token.decode(), token)
        )
        self.assertIsNone(response(token + b"x", False, "abcdef123456"))
        self.assertIsNone(response(token, False, "000000000000"))
        query = (
            b"\x00\x01\x01\x00\x00\x01"
            + b"\x00" * 6
            + bytes([len(token)])
            + token
            + b"\x07invalid\x00\x00\x01\x00\x01"
        )
        value = response(query, True, "abcdef123456")
        self.assertEqual(value[1][:4], b"\x00\x01\x81\x83")
        self.assertEqual(value[1][12:], query[12:])
        for length in range(len(query)):
            self.assertIsNone(response(query[:length], True, "abcdef123456"))
        self.assertIsNone(response(query + b"x", True, "abcdef123456"))
