/**
 * Typed DX layer for qql-wasm: ScoredPoint, ExecutionReport, error mapping.
 * Aligned with pyqql's ExecutionReport and nqql's dx-common.js.
 */

/**
 * Copy every own enumerable property of `data` onto `target` with
 * define-data-property semantics.
 *
 * `Object.assign`/plain assignment use `[[Set]]`, so an own `"__proto__"`
 * key (valid JSON payload data) would invoke the inherited
 * `Object.prototype.__proto__` setter — replacing the instance prototype —
 * instead of creating an own field. Defining the property keeps the
 * prototype intact and the key addressable.
 */
function defineOwnProperties(target, data) {
  if (data === null || data === undefined) {
    return target;
  }
  for (const key of Object.keys(data)) {
    Object.defineProperty(target, key, {
      value: data[key],
      writable: true,
      enumerable: true,
      configurable: true,
    });
  }
  return target;
}

export class ScoredPoint {
  constructor(data) {
    if (!data || typeof data !== 'object') {
      throw new TypeError('ScoredPoint requires a hit object');
    }
    this.id = data.id;
    this.score = data.score ?? 0;
    this.payload = data.payload ?? null;
    // `text` is derived from the payload's `text` field: the typed hit has
    // no separate text field.
    this.text = data.payload?.text ?? null;
    this.collection = data.collection ?? null;
    this.vector = data.vector ?? null;
    this.prefetch = data.prefetch ?? null;
    this.shard_key = data.shard_key ?? null;
    defineOwnProperties(this, data);
  }

  get(key, defaultValue = null) {
    // Attribute fields first (mirrors pyqql `ScoredPoint.get`): `id` and
    // `score` always resolve; nullable attributes fall back to `defaultValue`
    // when unset. Everything else reads through to the payload.
    if (key === 'id' || key === 'score') {
      return this[key];
    }
    if (
      key === 'payload' ||
      key === 'text' ||
      key === 'collection' ||
      key === 'vector' ||
      key === 'prefetch' ||
      key === 'shard_key'
    ) {
      const value = this[key];
      return value === null || value === undefined ? defaultValue : value;
    }
    // Own-property lookup only: `in` would resolve inherited names like
    // `"toString"` from `Object.prototype` and return them as payload data.
    if (
      this.payload &&
      typeof this.payload === 'object' &&
      Object.prototype.hasOwnProperty.call(this.payload, key)
    ) {
      return this.payload[key];
    }
    return defaultValue;
  }

  /**
   * Return a copy with `payload` stripped (mirrors pyqql
   * `ScoredPoint.without_payload()`).
   */
  withoutPayload() {
    return new ScoredPoint({ ...this, payload: null });
  }
}

function aggregateTelemetry(results) {
  let timeSum = null;
  let usage = null;
  let any = false;
  for (const res of results) {
    const tel = res && typeof res === 'object' ? res.telemetry : null;
    if (!tel || typeof tel !== 'object') continue;
    const hasTime = typeof tel.time_s === 'number';
    const hasUsage = tel.usage !== undefined && tel.usage !== null;
    if (!hasTime && !hasUsage) continue;
    any = true;
    if (hasTime) {
      timeSum = (timeSum ?? 0) + tel.time_s;
    }
    if (hasUsage) {
      usage = usage === null ? tel.usage : mergeUsage(usage, tel.usage);
    }
  }
  if (!any) return null;
  const out = {};
  if (timeSum !== null) out.time_s = timeSum;
  if (usage !== null) out.usage = usage;
  return out;
}

function mergeUsage(a, b) {
  if (!a || typeof a !== 'object') return b;
  if (!b || typeof b !== 'object') return a;
  const out = { ...a, ...b };
  if (a.hardware && b.hardware && typeof a.hardware === 'object' && typeof b.hardware === 'object') {
    const fields = [
      'cpu',
      'payload_io_read',
      'payload_io_write',
      'payload_index_io_read',
      'payload_index_io_write',
      'vector_io_read',
      'vector_io_write',
    ];
    const hardware = {};
    for (const field of fields) {
      const av = typeof a.hardware[field] === 'number' ? a.hardware[field] : 0;
      const bv = typeof b.hardware[field] === 'number' ? b.hardware[field] : 0;
      hardware[field] = av + bv;
    }
    out.hardware = hardware;
  }
  if (a.inference && b.inference && typeof a.inference === 'object' && typeof b.inference === 'object') {
    const models = { ...(a.inference.models ?? {}), ...(b.inference.models ?? {}) };
    for (const name of Object.keys(b.inference.models ?? {})) {
      const av = a.inference.models?.[name]?.tokens ?? 0;
      const bv = b.inference.models?.[name]?.tokens ?? 0;
      models[name] = { tokens: av + bv };
    }
    out.inference = { models };
  }
  return out;
}

const POINT_OPS = new Set(['QUERY', 'GET_POINTS', 'SCROLL', 'CROSS_RERANK']);

export class ExecutionReport {
  constructor(data) {
    this.ok = false;
    this.results = [];
    this.succeeded = 0;
    this.failed = 0;
    this._telemetry = null;
    defineOwnProperties(this, data);
    // When the plain report carries no aggregated telemetry but per-result
    // telemetry exists (older payloads), aggregate here so readers always use
    // `report.telemetry` instead of hand-rolling the sum.
    if ((this._telemetry === null || this._telemetry === undefined) && Array.isArray(this.results)) {
      const aggregated = aggregateTelemetry(this.results);
      if (aggregated !== null) {
        this._telemetry = aggregated;
      }
    }
  }

  get telemetry() {
    return this._telemetry ?? null;
  }

  set telemetry(value) {
    this._telemetry = value ?? null;
  }

  #resultAt(stmt) {
    const res = this.results;
    if (!Array.isArray(res) || res.length === 0) return undefined;
    const idx = stmt < 0 ? res.length + stmt : stmt;
    return res[idx];
  }

  hits(stmt = 0) {
    const res = this.#resultAt(stmt);
    if (!res || !POINT_OPS.has(res.operation) || !Array.isArray(res.data)) return [];
    return res.data.map((hit) => new ScoredPoint(hit));
  }

  points(stmt = 0) {
    return this.hits(stmt);
  }

  ids(stmt = 0) {
    return this.hits(stmt).map((hit) => hit.id);
  }

  facet(stmt = 0) {
    const res = this.#resultAt(stmt);
    if (!res || res.operation !== 'FACET' || !Array.isArray(res.data)) return [];
    return res.data;
  }

  count(stmt = 0) {
    const res = this.#resultAt(stmt);
    const data = res?.data;
    // Count / mutation payloads are `{count: n}`; status-only mutations
    // serialize `null`. Counts are u64 so they cross as BigInt — safe to
    // narrow here, collection sizes never approach MAX_SAFE_INTEGER.
    if (!data || typeof data !== 'object' || Array.isArray(data)) return 0;
    if (typeof data.count === 'bigint') return Number(data.count);
    return typeof data.count === 'number' ? data.count : 0;
  }

  groups(stmt = 0) {
    const res = this.#resultAt(stmt);
    if (!res || res.operation !== 'QUERY_GROUPS') return [];
    const groups = res.data?.groups;
    if (!Array.isArray(groups)) return [];
    return groups.map((group) => ({
      ...group,
      hits: Array.isArray(group?.hits)
        ? group.hits.map((hit) => new ScoredPoint(hit))
        : [],
    }));
  }

  /**
   * `SHOW COLLECTIONS` names for statement `stmt` (mirrors pyqql
   * `ExecutionReport.collections()`).
   */
  collections(stmt = 0) {
    const res = this.#resultAt(stmt);
    if (!res || res.operation !== 'SHOW_COLLECTIONS') return [];
    const names = res.data?.collections;
    return Array.isArray(names) ? names : [];
  }

  /**
   * `SHOW COLLECTION` metadata as an object, or `null` (mirrors pyqql
   * `ExecutionReport.collection()`).
   */
  collection(stmt = 0) {
    const res = this.#resultAt(stmt);
    if (!res || res.operation !== 'SHOW_COLLECTION') return null;
    const data = res.data;
    return data && typeof data === 'object' && !Array.isArray(data) ? data : null;
  }

  /**
   * `SHOW SHARD KEYS` keys (`string | number | bigint`; numeric keys above
   * MAX_SAFE_INTEGER cross as BigInt) for statement `stmt` (mirrors pyqql
   * `ExecutionReport.shard_keys()`).
   */
  shardKeys(stmt = 0) {
    const res = this.#resultAt(stmt);
    if (!res || res.operation !== 'SHOW_SHARD_KEYS') return [];
    const keys = res.data?.shard_keys;
    return Array.isArray(keys) ? keys : [];
  }

  /**
   * `SHOW QUOTAS` / `SET QUOTA` configuration as an object, or `null`
   * (mirrors pyqql `ExecutionReport.quotas()`).
   */
  quotas(stmt = 0) {
    const res = this.#resultAt(stmt);
    if (!res || (res.operation !== 'SHOW_QUOTAS' && res.operation !== 'SET_QUOTA')) {
      return null;
    }
    const data = res.data;
    return data && typeof data === 'object' && !Array.isArray(data) ? data : null;
  }
}

export function buildError(raw) {
  const message = raw instanceof Error ? raw.message : String(raw);
  try {
    const parsed = JSON.parse(message);
    if (parsed && parsed.code) {
      const error = new Error(parsed.message || message);
      error.code = parsed.code;
      error.kind = parsed.kind;
      error.span = parsed.span ?? null;
      error.fields = {};
      if (Array.isArray(parsed.fields)) {
        for (const f of parsed.fields) {
          if (f && f.key !== undefined) error.fields[f.key] = f.value;
        }
      }
      if (error.fields.request_id !== undefined) {
        error.request_id = error.fields.request_id;
      }
      return error;
    }
  } catch (_) {}
  return raw instanceof Error ? raw : new Error(message);
}

export function wrapReport(data) {
  if (data instanceof ExecutionReport) return data;
  return new ExecutionReport(data);
}

export async function executeHits(client, query, options) {
  const report = wrapReport(await client.execute(query, options));
  return report.hits(0);
}

const SCROLL_DEFAULT_BATCH_SIZE = 100;

function resolveScrollArgs(client, collection, options) {
  if (!client || typeof client.execute !== 'function') {
    throw new TypeError('scrollCursor requires a client with an execute() method');
  }
  if (typeof collection !== 'string' || !collection) {
    throw new TypeError('scrollCursor requires a non-empty collection name string');
  }
  if (
    options !== undefined &&
    options !== null &&
    (typeof options !== 'object' || Array.isArray(options))
  ) {
    throw new TypeError('scrollCursor options must be an object');
  }
  const batchSize = options?.batchSize ?? SCROLL_DEFAULT_BATCH_SIZE;
  if (!Number.isInteger(batchSize) || batchSize < 1) {
    throw new TypeError('options.batchSize must be an integer >= 1');
  }
  const where = options?.where ?? '';
  if (typeof where !== 'string') {
    throw new TypeError('options.where must be a QQL filter string');
  }
  const withPayload = options?.withPayload ?? true;
  if (typeof withPayload !== 'boolean') {
    throw new TypeError('options.withPayload must be a boolean');
  }
  const withVector = options?.withVector ?? false;
  if (typeof withVector !== 'boolean') {
    throw new TypeError('options.withVector must be a boolean');
  }
  const shardKey = options?.shardKey;
  if (
    shardKey !== undefined &&
    typeof shardKey !== 'string' &&
    typeof shardKey !== 'number' &&
    typeof shardKey !== 'bigint'
  ) {
    throw new TypeError('options.shardKey must be a string, number, or bigint');
  }
  const params = options?.params;
  if (params !== undefined) {
    if (typeof params !== 'object' || params === null || Array.isArray(params)) {
      throw new TypeError('options.params must be an object with named parameters');
    }
    if (Object.prototype.hasOwnProperty.call(params, 'cursor')) {
      throw new TypeError('options.params cannot contain reserved parameter "cursor"');
    }
  }
  return { batchSize, where: where.trim(), params, withPayload, withVector, shardKey };
}

function formatCollection(name) {
  if (typeof name !== 'string') return name;
  if (/^[a-zA-Z_][a-zA-Z0-9_]*$/.test(name)) {
    return name;
  }
  if ((name.startsWith('"') && name.endsWith('"')) || (name.startsWith("'") && name.endsWith("'"))) {
    return name;
  }
  return `"${name.replace(/"/g, '""')}"`;
}

function buildScrollStatement(collection, resolved, cursor) {
  let sql = `SCROLL FROM ${formatCollection(collection)}`;
  if (resolved.where) {
    sql += ` WHERE ${resolved.where}`;
  }
  let params = resolved.params ? { ...resolved.params } : undefined;
  if (cursor !== undefined) {
    sql += ' AFTER :cursor';
    params = params ? { ...params, cursor } : { cursor };
  }
  if (resolved.shardKey !== undefined) {
    if (typeof resolved.shardKey === 'number' || typeof resolved.shardKey === 'bigint') {
      sql += ` SHARD ${resolved.shardKey}`;
    } else {
      sql += ` SHARD '${String(resolved.shardKey).replace(/'/g, "''")}'`;
    }
  }
  if (resolved.withVector) {
    sql += ' WITH VECTOR';
  }
  sql += ` LIMIT ${resolved.batchSize}`;
  return { sql, params };
}

export async function* scrollCursor(client, collection, options) {
  const resolved = resolveScrollArgs(client, collection, options);
  let cursor;
  for (;;) {
    const { sql, params } = buildScrollStatement(collection, resolved, cursor);
    const raw = await client.execute(
      sql,
      params === undefined ? undefined : { params },
    );
    const report = wrapReport(raw);
    const hits = report.hits();
    if (hits.length === 0) {
      return;
    }
    const nextCursor = hits[hits.length - 1]?.id;
    if (cursor !== undefined && nextCursor === cursor) {
      return;
    }
    for (const hit of hits) {
      if (resolved.withPayload) {
        yield hit;
      } else {
        yield new ScoredPoint({ ...hit, payload: null });
      }
    }
    cursor = nextCursor;
  }
}

/**
 * Module-function calling convention (mirrors `nqql`'s `Client` methods).
 *
 * The wasm-bindgen `Client` class cannot grow JS-side methods the way the
 * `nqql` wrapper subclass does (`Client.scrollCursor/scrollStream` in
 * `nqql/index.js`), so `dx.js` exposes the same helpers as module-level
 * functions taking the client first: `scrollCursor(client, …)`,
 * `scrollStream(client, …)`, `executeHits(client, …)`. Works with any
 * object exposing `execute(sql, { params })` — the wasm `Client` qualifies.
 */

/**
 * WHATWG stream over {@link scrollCursor}. Prefers `ReadableStream.from`;
 * runtimes that predate it get a pull-driven `ReadableStream` wrapper —
 * one iterator advance per pull, which preserves the same backpressure (a
 * slow reader never buffers more than the stream's internal queue).
 * Throws clearly when no global `ReadableStream` exists at all.
 * Programmer errors (bad client/collection/options) throw synchronously
 * instead of surfacing on the first pull.
 */
export function scrollStream(client, collection, options) {
  resolveScrollArgs(client, collection, options);
  const iterator = scrollCursor(client, collection, options);
  const RS = typeof ReadableStream === 'function' ? ReadableStream : undefined;
  if (RS === undefined) {
    throw new Error('scrollStream requires a global ReadableStream');
  }
  if (typeof RS.from === 'function') {
    return RS.from(iterator);
  }
  return new RS({
    async pull(controller) {
      const step = await iterator.next();
      if (step.done) {
        controller.close();
      } else {
        controller.enqueue(step.value);
      }
    },
    async cancel() {
      await iterator.return();
    },
  });
}
