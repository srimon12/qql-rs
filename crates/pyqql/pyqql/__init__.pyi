from typing import (
    Any,
    AsyncIterator,
    Dict,
    Iterator,
    List,
    Literal,
    Optional,
    Tuple,
    TypedDict,
    Union,
)

__version__: str

class QqlError(Exception):
    message: str
    code: Optional[str]
    kind: Optional[str]
    span: Optional[Tuple[int, int]]
    fields: Dict[str, str]
    request_id: Optional[str]
    def __init__(
        self,
        message: str,
        code: Optional[str] = None,
        kind: Optional[str] = None,
        span: Optional[Tuple[int, int]] = None,
        fields: Optional[Dict[str, str]] = None,
    ) -> None: ...

# PEP 249 pragmatic-subset surface (see pyqql/_dbapi.py; canonical home of
# the DB-API names is pyqql/_errors.py — single hierarchy, no translation).
apilevel: str
threadsafety: int
paramstyle: str

Error = QqlError

class Warning(Exception): ...
class DatabaseError(Error): ...
class InterfaceError(Error): ...
class DataError(DatabaseError): ...
class OperationalError(DatabaseError): ...
class IntegrityError(DatabaseError): ...
class InternalError(DatabaseError): ...
class ProgrammingError(DatabaseError): ...
class NotSupportedError(DatabaseError): ...

class QqlSyntaxError(ProgrammingError, SyntaxError): ...
class QqlValidationError(ProgrammingError, DataError, ValueError): ...
class QqlExecutionError(OperationalError, RuntimeError): ...
class QqlTransportError(OperationalError, RuntimeError): ...
class QqlBackendError(OperationalError, RuntimeError): ...

class Connection:
    client: Any
    def __init__(self, client: Any = None, *args: Any, **kwargs: Any) -> None: ...
    def cursor(self) -> "Cursor": ...
    def commit(self) -> None: ...
    def rollback(self) -> None: ...
    def close(self) -> None: ...
    def __enter__(self) -> "Connection": ...
    def __exit__(self, exc_type: Any, exc_val: Any, exc_tb: Any) -> None: ...

class Cursor:
    arraysize: int
    connection: Connection
    description: Any
    rowcount: int
    def __init__(self, connection: Connection) -> None: ...
    def execute(self, sql: Any, params: Any = None) -> "Cursor": ...
    def executemany(self, sql: Any, seq_of_params: Any) -> "Cursor": ...
    def fetchone(self) -> Any: ...
    def fetchmany(self, size: Any = None) -> list: ...
    def fetchall(self) -> list: ...
    def nextset(self) -> Optional[bool]: ...
    def __iter__(self) -> Any: ...
    def callproc(self, *args: Any, **kwargs: Any) -> Any: ...
    def setinputsizes(self, *args: Any, **kwargs: Any) -> None: ...
    def setoutputsize(self, *args: Any, **kwargs: Any) -> None: ...
    def close(self) -> None: ...
    def __enter__(self) -> "Cursor": ...
    def __exit__(self, exc_type: Any, exc_val: Any, exc_tb: Any) -> None: ...

def connect(*args: Any, **kwargs: Any) -> Connection: ...

class _PrefetchResultRequired(TypedDict):
    score: Optional[float]


class PrefetchResult(_PrefetchResultRequired, total=False):
    """One `with_prefetch_scores` stage result; `prefetch` nests inner stages."""

    prefetch: Optional[List[Optional["PrefetchResult"]]]


class ScoredPoint:
    """Native typed hit returned by ExecutionReport.hits()."""

    id: Union[int, str]
    score: float
    payload: Optional[Dict[str, Any]]
    text: Optional[str]
    collection: Optional[str]
    vector: Optional[Any]
    prefetch: Optional[List[Optional[PrefetchResult]]]
    def __getitem__(self, key: str) -> Any: ...
    def get(self, key: str, default: Any = None) -> Any: ...
    def without_payload(self) -> "ScoredPoint": ...
    def __repr__(self) -> str: ...

# ── Execution results ────────────────────────────────────────────

#: Category of a single failed query in a batch (Qdrant 1.20.3).
QueryBatchErrorCode = Literal["point_not_found", "not_found", "bad_request", "other"]


class _QueryBatchErrorRequired(TypedDict):
    code: QueryBatchErrorCode
    message: str


class QueryBatchError(_QueryBatchErrorRequired, total=False):
    """Error of a single failed query in a batch.

    `point_id` is the missing point when `code` is `"point_not_found"` and is
    absent otherwise.
    """

    point_id: Union[int, str]


class _ExecResponseRequired(TypedDict):
    ok: bool
    operation: str
    message: str
    data: Any


class ExecResponse(_ExecResponseRequired, total=False):
    """One serialized statement result (an item of `ExecutionReport.results`).

    `telemetry` is present only when the backend reported it. `batch_error` is
    present only on a failed `BATCH { … } PARAMS (on_error = 'fail_query')`
    member, which reports `ok=False`, `data=None`, and
    `message="QQL-BATCH-QUERY-ERROR [<code>]: <message>"`.
    """

    telemetry: Dict[str, Any]
    batch_error: QueryBatchError


class ExecutionReport:
    """Native typed report returned by Client.execute()."""

    @classmethod
    def from_results(cls, results: List[Dict[str, Any]]) -> "ExecutionReport":
        """Build an offline report from result specs; a spec may carry
        `batch_error` (`{code, message, point_id?}`), which is kept as given.
        Hits may carry `prefetch` (`[{score, prefetch?} | None, ...]`)."""
        ...
    @property
    def ok(self) -> bool: ...
    @property
    def results(self) -> List[ExecResponse]: ...
    @property
    def succeeded(self) -> int: ...
    @property
    def failed(self) -> int: ...
    @property
    def telemetry(self) -> Optional[Dict[str, Any]]: ...
    def hits(self, stmt: int = 0) -> List[ScoredPoint]: ...
    def points(self, stmt: int = 0) -> List[ScoredPoint]: ...
    def ids(self, stmt: int = 0) -> List[Any]: ...
    def facet(self, stmt: int = 0) -> List[Dict[str, Any]]: ...
    def count(self, stmt: int = 0) -> int: ...
    def groups(self, stmt: int = 0) -> List[Dict[str, Any]]: ...
    def collections(self, stmt: int = 0) -> List[str]: ...
    def collection(self, stmt: int = 0) -> Optional[Dict[str, Any]]: ...
    def shard_keys(self, stmt: int = 0) -> List[Any]: ...
    def quotas(self, stmt: int = 0) -> Optional[Dict[str, Any]]: ...
    def __getitem__(self, key: str) -> Any: ...
    def get(self, key: str, default: Any = None) -> Any: ...
    def __repr__(self) -> str: ...

class Stmt:
    # NOTE: Stmt has no constructor — instances come from `parse()`.
    @property
    def bound(self) -> bool:
        """Whether parameters have already been bound (re-binding raises `QQL-BIND-ALREADY-BOUND`)."""
        ...
    @property
    def shard_key(self) -> Optional[Union[str, int]]:
        """Keyword keys read as `str`, numeric keys as `int` (`None` when unset)."""
        ...
    @shard_key.setter
    def shard_key(self, value: Optional[Union[str, int]]) -> None: ...
    def inject_filter(self, field: str, op: str, value: Any) -> None: ...
    def to_dict(self) -> Dict[str, Any]: ...
    def to_json(self) -> str: ...
    def bind(
        self, params: Optional[Union[Dict[str, Any], List[Any]]] = None
    ) -> "Stmt": ...
    def compile_route(
        self, params: Optional[Union[Dict[str, Any], List[Any]]] = None
    ) -> Dict[str, Any]: ...
    def explain(self) -> Dict[str, Any]: ...
    def __str__(self) -> str: ...
    def __repr__(self) -> str: ...

class HttpEmbedder:
    def __init__(
        self,
        endpoint: str,
        model: str,
        dimension: int,
        api_key: Optional[str] = None,
        multi_endpoint: Optional[str] = None,
        multi_api_key: Optional[str] = None,
        multi_model: Optional[str] = None,
        multi_dimension: Optional[int] = None,
        image_endpoint: Optional[str] = None,
        image_api_key: Optional[str] = None,
        image_model: Optional[str] = None,
        image_dimension: Optional[int] = None,
        rerank_endpoint: Optional[str] = None,
        rerank_api_key: Optional[str] = None,
        rerank_model: Optional[str] = None,
    ) -> None: ...
    @property
    def endpoint(self) -> str: ...
    @property
    def api_key(self) -> str: ...
    @property
    def model(self) -> str: ...
    @property
    def dimension(self) -> int: ...
    @property
    def multi_endpoint(self) -> Optional[str]: ...
    @property
    def multi_api_key(self) -> Optional[str]: ...
    @property
    def multi_model(self) -> Optional[str]: ...
    @property
    def multi_dimension(self) -> int: ...
    @property
    def image_endpoint(self) -> Optional[str]: ...
    @property
    def image_api_key(self) -> Optional[str]: ...
    @property
    def image_model(self) -> Optional[str]: ...
    @property
    def image_dimension(self) -> int: ...
    @property
    def rerank_endpoint(self) -> Optional[str]: ...
    @property
    def rerank_api_key(self) -> Optional[str]: ...
    @property
    def rerank_model(self) -> Optional[str]: ...

class Client:
    def __init__(
        self,
        url: str = "http://localhost:6333",
        api_key: Optional[str] = None,
        use_grpc: bool = False,
        embedder: Optional[HttpEmbedder] = None,
        route_affinity: Optional[str] = None,
    ) -> None: ...
    @property
    def route_affinity(self) -> Optional[str]: ...
    def execute(
        self,
        query: Union[str, Stmt, List[Union[str, Stmt]]],
        *,
        params: Optional[Union[Dict[str, Any], List[Any]]] = None,
        on_error: str = "stop",
    ) -> ExecutionReport:
        """Execute QQL query strings or Stmt objects directly against Qdrant.

        Supports search, hybrid fusion, and formula queries:
            client.execute("QUERY FORMULA score * 0.8 + views * 0.2 FROM docs LIMIT 10")

        Note:
            Do not pass QQL formula strings into `qdrant_client.models.FormulaQuery`!
            In Qdrant SDK, `FormulaQuery` expects an object tree of Expression classes,
            not query text. Use `Client.execute()` to run QQL formulas natively.
            Prefer bare `score` over `$score` to avoid shell variable interpolation.
        """
        ...
    async def execute_async(
        self,
        query: Union[str, Stmt, List[Union[str, Stmt]]],
        *,
        params: Optional[Union[Dict[str, Any], List[Any]]] = None,
        on_error: str = "stop",
    ) -> ExecutionReport: ...
    def execute_hits(
        self,
        query: Union[str, Stmt, List[Union[str, Stmt]]],
        *,
        params: Optional[Union[Dict[str, Any], List[Any]]] = None,
        on_error: str = "stop",
        stmt: int = 0,
    ) -> List[ScoredPoint]: ...
    async def execute_async_hits(
        self,
        query: Union[str, Stmt, List[Union[str, Stmt]]],
        *,
        params: Optional[Union[Dict[str, Any], List[Any]]] = None,
        on_error: str = "stop",
        stmt: int = 0,
    ) -> List[ScoredPoint]: ...
    def explain(self, query: Union[str, Stmt]) -> Dict[str, Any]: ...
    def explain_analyze(
        self,
        query: Union[str, Stmt],
        *,
        params: Optional[Union[Dict[str, Any], List[Any]]] = None,
        on_error: str = "stop",
    ) -> Dict[str, Any]: ...
    def compile(self, query: str, params: Optional[Union[Dict[str, Any], List[Any]]] = None) -> Dict[str, Any]: ...
    def upsert_many(
        self,
        collection: str,
        rows: List[Dict[str, Any]],
        *,
        batch_size: int = 100,
        on_error: str = "stop",
    ) -> ExecutionReport: ...
    def scroll_cursor(
        self,
        collection: str,
        *,
        batch_size: int = 100,
        where: str = "",
        params: Optional[Dict[str, Any]] = None,
        with_payload: bool = True,
        with_vector: bool = False,
        shard_key: Optional[Union[str, int]] = None,
    ) -> Iterator[ScoredPoint]: ...
    async def scroll_cursor_async(
        self,
        collection: str,
        *,
        batch_size: int = 100,
        where: str = "",
        params: Optional[Dict[str, Any]] = None,
        with_payload: bool = True,
        with_vector: bool = False,
        shard_key: Optional[Union[str, int]] = None,
    ) -> AsyncIterator[ScoredPoint]: ...
    def close(self) -> None: ...
    @property
    def is_closed(self) -> bool: ...
    def __enter__(self) -> "Client": ...
    def __exit__(self, exc_type: Any, exc_val: Any, exc_tb: Any) -> Optional[bool]: ...

Query = Union[str, Stmt, List[Union[str, Stmt]]]

def parse(input: str) -> List[Stmt]: ...
def parse_json(input: str) -> str: ...
def is_valid(input: str) -> bool: ...
def fmt(input: str) -> str:
    """Format QQL source into canonical form (parity with `qql fmt` / WASM `formatQuery`).

    Accepts one statement or a semicolon-delimited script; preserves comments
    and blank lines. Raises `QqlSyntaxError` on invalid source.
    """
    ...
def explain(query: Union[str, Stmt]) -> Dict[str, Any]: ...
def compile(query: str, params: Optional[Union[Dict[str, Any], List[Any]]] = None) -> Dict[str, Any]: ...
def tokenize(input: str) -> List[Dict[str, Any]]: ...
def inject_filter(query: Union[str, Stmt], field: str, op: str, value: Any) -> Stmt: ...
def bind(
    query: Union[str, Stmt],
    params: Optional[Union[Dict[str, Any], List[Any]]] = None,
    *,
    truncate_vectors: bool = False,
) -> Union[str, Stmt]: ...
def execute(
    query: Query,
    *,
    params: Optional[Union[Dict[str, Any], List[Any]]] = None,
    url: str = "http://localhost:6333",
    api_key: Optional[str] = None,
    use_grpc: bool = False,
    embedder: Optional[HttpEmbedder] = None,
    on_error: str = "stop",
    route_affinity: Optional[str] = None,
) -> ExecutionReport: ...
async def execute_async(
    query: Query,
    *,
    params: Optional[Union[Dict[str, Any], List[Any]]] = None,
    url: str = "http://localhost:6333",
    api_key: Optional[str] = None,
    use_grpc: bool = False,
    embedder: Optional[HttpEmbedder] = None,
    on_error: str = "stop",
    route_affinity: Optional[str] = None,
) -> ExecutionReport: ...
def execute_hits(
    query: Query,
    *,
    params: Optional[Union[Dict[str, Any], List[Any]]] = None,
    url: str = "http://localhost:6333",
    api_key: Optional[str] = None,
    use_grpc: bool = False,
    embedder: Optional[HttpEmbedder] = None,
    on_error: str = "stop",
    route_affinity: Optional[str] = None,
    stmt: int = 0,
) -> List[ScoredPoint]: ...
async def execute_async_hits(
    query: Query,
    *,
    params: Optional[Union[Dict[str, Any], List[Any]]] = None,
    url: str = "http://localhost:6333",
    api_key: Optional[str] = None,
    use_grpc: bool = False,
    embedder: Optional[HttpEmbedder] = None,
    on_error: str = "stop",
    route_affinity: Optional[str] = None,
    stmt: int = 0,
) -> List[ScoredPoint]: ...
