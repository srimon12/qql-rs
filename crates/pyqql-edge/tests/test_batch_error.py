"""Offline tests for typed per-query batch errors (Qdrant 1.20.3).

A failed member of `BATCH { … } PARAMS (on_error = 'fail_query')` comes back
as one `ExecutionReport.results` entry with `ok=False`, `data=None`,
`message="QQL-BATCH-QUERY-ERROR [<code>]: <message>"`, and a typed
`batch_error` dict. `ExecutionReport.from_results` rebuilds that shape
offline, so the serialized contract is asserted without a Qdrant server.
"""

import unittest

from pyqql_edge import ExecutionReport


class TestQueryBatchError(unittest.TestCase):
    def test_failed_member_keeps_typed_batch_error(self):
        report = ExecutionReport.from_results(
            [
                {"operation": "QUERY", "hits": [{"id": 1, "score": 0.9}]},
                {
                    "operation": "QUERY",
                    "batch_error": {
                        "code": "point_not_found",
                        "message": "No point with id 42 found",
                        "point_id": 42,
                    },
                },
            ]
        )
        self.assertFalse(report.ok)
        self.assertEqual((report.succeeded, report.failed), (1, 1))

        ok, failed = report.results
        self.assertNotIn("batch_error", ok)
        self.assertFalse(failed["ok"])
        self.assertIsNone(failed["data"])
        self.assertEqual(
            failed["message"],
            "QQL-BATCH-QUERY-ERROR [point_not_found]: No point with id 42 found",
        )
        self.assertEqual(
            failed["batch_error"],
            {
                "code": "point_not_found",
                "message": "No point with id 42 found",
                "point_id": 42,
            },
        )

    def test_point_id_omitted_when_absent_and_string_ids_kept(self):
        report = ExecutionReport.from_results(
            [
                {
                    "operation": "QUERY",
                    "batch_error": {"code": "bad_request", "message": "bad query"},
                },
                {
                    "operation": "QUERY",
                    "batch_error": {
                        "code": "point_not_found",
                        "message": "missing",
                        "point_id": "5c56c793-69f3-4fbf-87e6-c4bf54c28c26",
                    },
                },
            ]
        )
        first, second = report.results
        self.assertNotIn("point_id", first["batch_error"])
        self.assertEqual(
            second["batch_error"]["point_id"],
            "5c56c793-69f3-4fbf-87e6-c4bf54c28c26",
        )

    def test_unknown_code_maps_to_other(self):
        report = ExecutionReport.from_results(
            [
                {
                    "operation": "QUERY",
                    "batch_error": {"code": "something_new", "message": "x"},
                }
            ]
        )
        (failed,) = report.results
        self.assertEqual(failed["batch_error"]["code"], "other")
        self.assertEqual(failed["message"], "QQL-BATCH-QUERY-ERROR [other]: x")

    def test_malformed_batch_error_rejected(self):
        with self.assertRaises(TypeError):
            ExecutionReport.from_results([{"operation": "QUERY", "batch_error": "boom"}])
        with self.assertRaises(KeyError):
            ExecutionReport.from_results(
                [{"operation": "QUERY", "batch_error": {"message": "no code"}}]
            )


if __name__ == "__main__":
    unittest.main()
