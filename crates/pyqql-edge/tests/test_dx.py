import importlib
import os
import unittest

SDK_NAME = os.environ.get(
    "PYQQL_MODULE",
    "pyqql_edge" if "pyqql-edge" in os.path.abspath(__file__) else "pyqql",
)
sdk = importlib.import_module(SDK_NAME)


class TestDxImprovements(unittest.TestCase):
    def test_prepared_statement_binding_and_compile_route(self):
        # 1. execute(Stmt, params=...) / Stmt.bind prepared statements
        stmt = sdk.parse("QUERY :v FROM test_coll LIMIT :lim")[0]
        self.assertIn(":v", repr(stmt))
        self.assertEqual(str(stmt), "QUERY :v FROM test_coll LIMIT :lim")

        bound = stmt.bind({"v": [0.1, 0.2, 0.3], "lim": 5})
        self.assertEqual(
            str(bound), "QUERY [0.1, 0.2, 0.3] FROM test_coll LIMIT 5"
        )

        route = stmt.compile_route(params={"v": [0.1, 0.2, 0.3], "lim": 5})
        self.assertEqual(route["method"], "POST")
        self.assertEqual(route["path"], "/collections/test_coll/points/query")
        self.assertEqual(route["payload"]["limit"], 5)
        self.assertEqual(len(route["payload"]["query"]["nearest"]), 3)

        # Module compile and Client.compile accept params too
        # (parity with nqql compile / Client.compile).
        route2 = sdk.compile(
            "QUERY :v FROM test_coll LIMIT :lim",
            params={"v": [0.1, 0.2, 0.3], "lim": 5},
        )
        self.assertEqual(route2["payload"]["limit"], 5)
        self.assertEqual(len(route2["payload"]["query"]["nearest"]), 3)

    def test_vector_truncation_for_readable_eyeball(self):
        # 7. bind() vector truncation for human readability
        vec = [0.1 * i for i in range(128)]
        s = sdk.bind("QUERY :v FROM test_coll", {"v": vec}, truncate_vectors=True)
        self.assertIn("... (128 dims)", s)
        self.assertNotIn(str(vec[-1]), s)

    def test_dotted_and_nested_parameters(self):
        # 3. Dotted and nested parameter names
        nested_params = {"loc": {"lat": 12.34, "lon": 56.78}}
        s = sdk.bind(
            "QUERY [0.1, 0.2] FROM test_coll WHERE lat = :loc.lat AND lon = :loc.lon",
            nested_params,
        )
        self.assertEqual(
            s,
            "QUERY [0.1, 0.2] FROM test_coll WHERE lat = 12.34 AND lon = 56.78",
        )

        flat_params = {"loc.lat": 12.34, "loc.lon": 56.78}
        s2 = sdk.bind(
            "QUERY [0.1, 0.2] FROM test_coll WHERE lat = :loc.lat AND lon = :loc.lon",
            flat_params,
        )
        self.assertEqual(
            s2,
            "QUERY [0.1, 0.2] FROM test_coll WHERE lat = 12.34 AND lon = 56.78",
        )

    def test_execution_report_and_scored_point(self):
        # 4, 5, 8. ScoredPoint, ExecutionReport typed accessors (no JSON
        # envelope hydration: the report is built from typed specs).
        rep = sdk.ExecutionReport.from_results(
            [
                {
                    "operation": "QUERY",
                    "message": "Found 2 hits",
                    "hits": [
                        {
                            "id": 936746218411023069,
                            "score": 0.95,
                            "payload": {"title": "Doc 1", "text": "Doc 1"},
                            "collection": "coll_a",
                        },
                        {
                            "id": "c87bb3c1-a201-447a-8f5f-1555df27d14d",
                            "score": 0.82,
                            "payload": {"title": "Doc 2", "text": "Doc 2"},
                            "collection": "coll_a",
                        },
                    ],
                },
                {
                    "operation": "FACET",
                    "message": "Found 2 facet hit(s)",
                    "facet": [
                        {"value": "tech", "count": 10},
                        {"value": "news", "count": 4},
                    ],
                },
                {
                    "operation": "COUNT",
                    "message": "Count: 42",
                    "count": 42,
                },
            ]
        )
        self.assertTrue(rep.ok)
        self.assertTrue(rep["ok"])
        self.assertEqual(rep.succeeded, 3)
        self.assertEqual(rep["succeeded"], 3)

        # 8. Typed ScoredPoint
        hits = rep.hits(0)
        self.assertEqual(len(hits), 2)
        # 5. ID integer vs string
        self.assertEqual(hits[0].id, 936746218411023069)
        self.assertEqual(hits[0]["id"], 936746218411023069)
        self.assertIsInstance(hits[0].id, int)
        self.assertIsInstance(hits[1].id, str)
        self.assertEqual(hits[0].score, 0.95)
        self.assertEqual(hits[0]["score"], 0.95)
        self.assertEqual(hits[0]["title"], "Doc 1")
        self.assertEqual(hits[0].get("title"), "Doc 1")
        self.assertEqual(hits[0].collection, "coll_a")
        # `text` is derived from the typed payload's `text` field.
        self.assertEqual(hits[0].text, "Doc 1")

        # Point IDs accessor
        self.assertEqual(
            rep.ids(0),
            [936746218411023069, "c87bb3c1-a201-447a-8f5f-1555df27d14d"],
        )

        # 4. Facet normalized hits
        facet = rep.facet(1)
        self.assertEqual(len(facet), 2)
        self.assertEqual(facet[0]["value"], "tech")

        # Count accessor
        self.assertEqual(rep.count(2), 42)

        # Vector default and negative index safety
        self.assertIsNone(hits[0].vector)
        self.assertEqual(rep.hits(-10), [])
        self.assertEqual(rep.points(-10), [])
        self.assertEqual(rep.facet(-10), [])
        self.assertEqual(rep.count(-10), 0)
        self.assertEqual(rep.groups(-10), [])

    def test_scored_point_prefetch(self):
        # `with_prefetch_scores` per-prefetch results round-trip through
        # ExecutionReport.from_results and the native ScoredPoint views.
        rep = sdk.ExecutionReport.from_results(
            [
                {
                    "operation": "QUERY",
                    "hits": [
                        {
                            "id": 1,
                            "score": 0.9,
                            "payload": {"title": "Doc"},
                            "prefetch": [
                                {"score": 0.8},
                                None,
                                {
                                    "score": None,
                                    "prefetch": [{"score": 0.7}, None],
                                },
                            ],
                        },
                        {"id": 2, "score": 0.5},
                        {"id": 3, "score": 0.4, "prefetch": None},
                    ],
                }
            ]
        )
        hits = rep.hits()
        expected = [
            {"score": 0.8},
            None,
            {"score": None, "prefetch": [{"score": 0.7}, None]},
        ]
        self.assertEqual(hits[0].prefetch, expected)
        self.assertEqual(hits[0]["prefetch"], expected)
        self.assertNotIn("prefetch", hits[0].prefetch[0])
        self.assertIsNone(hits[0].prefetch[1])
        self.assertIsNone(hits[0].prefetch[2]["score"])
        self.assertIsNone(hits[1].prefetch)
        self.assertIsNone(hits[1]["prefetch"])
        self.assertIsNone(hits[2].prefetch)

        self.assertEqual(hits[0].get("prefetch"), expected)
        self.assertEqual(hits[1].get("prefetch", "default"), "default")
        self.assertEqual(hits[2].get("prefetch", "default"), "default")

        stripped = hits[0].without_payload()
        self.assertIsNone(stripped.payload)
        self.assertEqual(stripped.prefetch, expected)
        self.assertEqual(hits[0].payload, {"title": "Doc"})

        for bad in ("bad", {"score": 1.0}, [{"score": "bad"}], [{}], [42]):
            with self.subTest(prefetch=bad):
                with self.assertRaises(TypeError):
                    sdk.ExecutionReport.from_results(
                        [
                            {
                                "operation": "QUERY",
                                "hits": [{"id": 1, "prefetch": bad}],
                            }
                        ]
                    )

    def test_execution_report_groups_accessor(self):
        # GROUP BY results come back as typed `{id, hits}` dicts whose hits
        # are native ScoredPoint objects (pyqql parity with nqql's
        # ExecutionReport.groups()).
        ExecutionReport = sdk.ExecutionReport

        grouped = ExecutionReport.from_results(
            [
                {
                    "operation": "QUERY_GROUPS",
                    "message": "Found 2 group(s)",
                    "groups": [
                        {"id": "a", "hits": [{"id": 1, "score": 0.9}]},
                        {"id": "b", "hits": [{"id": 2, "score": 0.8}]},
                    ],
                }
            ]
        )
        self.assertEqual(len(grouped.groups()), 2)
        self.assertEqual(grouped.groups()[0]["id"], "a")
        self.assertEqual(grouped.groups()[0]["hits"][0].id, 1)
        self.assertEqual(ExecutionReport.from_results([]).groups(), [])

    def test_execution_report_typed_metadata_accessors(self):
        # New typed per-statement getters for the metadata ExecData variants.
        ExecutionReport = sdk.ExecutionReport
        rep = ExecutionReport.from_results(
            [
                {"operation": "SHOW_COLLECTIONS", "collections": ["docs", "images"]},
                {
                    "operation": "SHOW_COLLECTION",
                    "collection": {
                        "status": "green",
                        "points_count": 12,
                        "segments_count": 2,
                    },
                },
                {"operation": "SHOW_SHARD_KEYS", "shard_keys": ["tenant_a", 7]},
                {
                    "operation": "SHOW_QUOTAS",
                    "quotas": {"enabled": True, "max_disk_usage_percent": 80},
                },
            ]
        )
        self.assertEqual(rep.collections(0), ["docs", "images"])
        self.assertEqual(rep.collections(1), [])
        info = rep.collection(1)
        self.assertEqual(info["status"], "green")
        self.assertEqual(info["points_count"], 12)
        self.assertEqual(info["segments_count"], 2)
        self.assertIsNone(rep.collection(0))
        self.assertEqual(rep.shard_keys(2), ["tenant_a", 7])
        self.assertEqual(rep.quotas(3)["max_disk_usage_percent"], 80)
        self.assertIsNone(rep.quotas(0))
        self.assertEqual(rep.collections(-10), [])
        self.assertEqual(rep.shard_keys(-10), [])

    def test_typed_buffer_vector_params(self):
        # Buffer-protocol vectors bind identically to plain lists (no server).
        import array

        vec = [0.1, 0.2, 0.3, 0.4]
        q = "QUERY :v FROM test_coll USING dense LIMIT 2"
        expected = str(sdk.parse(q)[0].bind({"v": vec}))
        self.assertIn("[0.1, 0.2, 0.3, 0.4]", expected)

        for buf in (
            array.array("d", vec),
            array.array("f", vec),
            memoryview(array.array("d", vec)),
        ):
            with self.subTest(buf=type(buf).__name__):
                self.assertEqual(str(sdk.parse(q)[0].bind({"v": buf})), expected)

        np = None
        try:
            import numpy

            np = numpy
        except ImportError:
            pass
        if np is not None:
            for arr in (
                np.array(vec, dtype=np.float64),
                np.array(vec, dtype=np.float32),
            ):
                with self.subTest(buf=f"numpy-{arr.dtype}"):
                    self.assertEqual(str(sdk.parse(q)[0].bind({"v": arr})), expected)
            # Non-contiguous views keep the tolist() path (same values).
            strided = np.array(vec * 2, dtype=np.float64)[::2]
            strided_expected = str(sdk.parse(q)[0].bind({"v": list(strided)}))
            self.assertEqual(
                str(sdk.parse(q)[0].bind({"v": strided})), strided_expected
            )
            # 2-D arrays keep prior behavior: tolist() path, binds exactly
            # like the equivalent nested lists.
            two_d = np.array([[0.1, 0.2], [0.3, 0.4]])
            self.assertEqual(
                str(sdk.parse(q)[0].bind({"v": two_d})),
                str(sdk.parse(q)[0].bind({"v": [[0.1, 0.2], [0.3, 0.4]]})),
            )

        # Module bind + compile equivalence, incl. flat {data, dim}.
        self.assertEqual(
            sdk.bind(q, {"v": array.array("d", vec)}), sdk.bind(q, {"v": vec})
        )
        self.assertEqual(
            sdk.compile(q, {"v": array.array("d", vec)}),
            sdk.compile(q, {"v": vec}),
        )
        flat = sdk.bind(
            "QUERY VECTOR :m FROM test_coll USING dense",
            {"m": {"data": vec, "dim": 2}},
        )
        nested = sdk.bind(
            "QUERY VECTOR :m FROM test_coll USING dense",
            {"m": [[0.1, 0.2], [0.3, 0.4]]},
        )
        # String bind renders the dict literally; both re-parse to the same
        # chunked MultiDense statement.
        self.assertEqual(
            str(sdk.parse(flat)[0]), str(sdk.parse(nested)[0])
        )

        # Positional ? with buffers.
        qp = "QUERY ? FROM test_coll USING dense LIMIT 1"
        self.assertEqual(
            str(sdk.parse(qp)[0].bind([array.array("d", vec)])),
            str(sdk.parse(qp)[0].bind([vec])),
        )

        # Bytes are not float buffers — same unsupported-value error as before.
        with self.assertRaises(ValueError):
            sdk.parse(q)[0].bind({"v": b"\x00\x01"})

    def test_u64_ids_bind_exactly(self):
        # Python ints above i64::MAX keep their exact u64 value (`Value::UInt`):
        # no float fallback, no precision loss.
        stmt = sdk.parse("UPSERT INTO c VALUES {id: :id}")[0]
        self.assertIn(
            "18446744073709551615", str(stmt.bind({"id": 2**64 - 1}))
        )
        self.assertIn("9223372036854775808", str(stmt.bind({"id": 2**63})))

    def test_u64_filter_and_payload_values_bind_exactly(self):
        payload_bound = sdk.bind(
            "UPSERT INTO c VALUES {id: 1, ts: :ts, snowflake: :sf}",
            {"ts": 2**63, "sf": 2**64 - 1},
        )
        self.assertIn("9223372036854775808", payload_bound)
        self.assertIn("18446744073709551615", payload_bound)
        filter_bound = sdk.bind(
            "QUERY [0.1] FROM c WHERE ts = :ts AND snowflake = :sf",
            {"ts": 2**63, "sf": 2**64 - 1},
        )
        self.assertIn("9223372036854775808", filter_bound)
        self.assertIn("18446744073709551615", filter_bound)

    def test_out_of_range_integer_raises(self):
        # Beyond u64::MAX (or below i64::MIN) fails closed instead of binding
        # a rounded float.
        for bad in (2**64, -(2**63) - 1):
            with self.subTest(value=bad):
                with self.assertRaises(OverflowError):
                    sdk.bind("QUERY [0.1] FROM c WHERE id = :id", {"id": bad})

    def test_bound_u64_round_trips_through_a_report(self):
        rep = sdk.ExecutionReport.from_results(
            [{"operation": "QUERY", "hits": [{"id": 2**64 - 1, "score": 1.0}]}]
        )
        self.assertEqual(rep.hits(0)[0].id, 2**64 - 1)

    def test_long_float_lists_pack_as_f32_vectors(self):
        # Flat list[float] params with >= 32 elements bind as f32 vectors
        # (same representation as numpy / array.array buffers); shorter and
        # nested float lists plus int lists keep exact Value::List semantics.
        q = "QUERY :v FROM test_coll USING dense LIMIT 2"
        f64_sentinel = 1.0000000001

        long_bound = str(sdk.parse(q)[0].bind({"v": [f64_sentinel] + [0.5] * 31}))
        self.assertIn("[1.0, 0.5", long_bound)
        self.assertNotIn(str(f64_sentinel), long_bound)

        short_bound = str(
            sdk.parse("UPSERT INTO c VALUES {id: 1, x: :v}")[0].bind(
                {"v": [f64_sentinel] + [0.5] * 30}
            )
        )
        self.assertIn("[1.0000000001, 0.5", short_bound)

        nested_bound = sdk.bind(
            "QUERY VECTOR :v FROM test_coll USING dense",
            {"v": [[f64_sentinel, 2.0]]},
        )
        self.assertIn("[[1.0000000001, 2.0]]", nested_bound)

        int_bound = sdk.bind(
            "QUERY [0.1] FROM test_coll WHERE x = :v", {"v": list(range(32))}
        )
        self.assertIn("[0, 1, 2,", int_bound)

        # Non-finite floats still fail closed on both sides of the threshold.
        for bad_vec in ([float("nan")] + [0.0] * 31, [float("nan")]):
            with self.subTest(length=len(bad_vec)):
                with self.assertRaises(ValueError):
                    sdk.bind(q, {"v": bad_vec})

        # Equivalence: list-bound long vectors match numpy f32 buffers.
        try:
            import numpy
        except ImportError:
            return
        vec = [0.1 * i for i in range(128)]
        self.assertEqual(
            str(sdk.parse(q)[0].bind({"v": vec})),
            str(sdk.parse(q)[0].bind({"v": numpy.array(vec, dtype=numpy.float32)})),
        )

    def test_upsert_many_surface(self):
        # Bulk ingest lives on the client next to execute — one `:rows`
        # template prepared once, no hand-rolled batch loops. Offline: pin
        # the batch contract callers rely on (live chunking is covered by
        # Rust mock tests + integration tests).
        import inspect

        parameters = inspect.signature(sdk.Client.upsert_many).parameters
        self.assertEqual(parameters["batch_size"].default, 100)
        self.assertEqual(parameters["on_error"].default, "stop")


if __name__ == "__main__":
    unittest.main()
