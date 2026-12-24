# QQL filter reference

All `WHERE` forms (queries, scroll, count, facet, mutation selectors). Routing (`SHARD`) is a sibling of `WHERE`, never inside it. Deep docs: [filters](https://qql.veristamp.in/docs/language/filters/).

```sql
WHERE category = 'tech' AND rating >= 4.5 AND rating != 3;
WHERE created_at BETWEEN 1704067200 AND 1767139200;          -- inclusive
WHERE status IN ('open', 'acked') AND status NOT IN ('archived');
WHERE id = 1;  WHERE id IN (1, 2);                           -- point-ID predicate
WHERE deleted_at IS NULL AND tags IS NOT EMPTY;
WHERE (severity >= 3 AND status = 'open') OR NOT (category = 'deprecated');
WHERE MIN SHOULD 2 (status = 'active', priority = 'high', category = 'tech');
WHERE NESTED('reviews', rating > 4);
WHERE tags VALUES_COUNT >= 2;
WHERE HAS_VECTOR 'dense';
WHERE SLICE (4, 1);                                          -- 0 <= index < total
```

## Text and keyword match

| Form | Matches | Index |
|---|---|---|
| `title MATCH 'vector db'` | full-text match | text |
| `title MATCH ANY ('a', 'b')` | any listed value | keyword |
| `tags MATCH EXCEPT ('a', 'b')` | none of the values (non-empty list) | keyword |
| `title MATCH PHRASE 'machine washable'` | ordered tokens | text, `phrase_matching = true` |
| `title MATCH TOKENS 'red shoes'` | any token (`MatchTextAny`) | text |
| `title MATCH PREFIX 'Comp'` | starts with | keyword, `prefix = true` |
| `sku MATCH SUBSTRING 'XL-'` | contains, byte-wise, case-sensitive (Qdrant 1.20+) | keyword `prefix = true`, else payload scan |

`MATCH SUBSTRING` runs on REST, gRPC, and edge (`qdrant-edge` 0.10.0). [Docs](https://qql.veristamp.in/docs/language/filters/#match-a-substring).

## Geo

```sql
WHERE location GEO_RADIUS { center: {lat: 48.8566, lon: 2.3522}, radius: 5000 };
WHERE location GEO_BBOX { top_left: {lat: 48.86, lon: 2.34}, bottom_right: {lat: 48.85, lon: 2.36} };
WHERE area GEO_POLYGON { exterior: [{lat: 48.86, lon: 2.34}, {lat: 48.85, lon: 2.36}, {lat: 48.85, lon: 2.34}], interiors: [] };
```

## Rules

- `IS NULL` matches missing or null; `IS EMPTY` matches present-but-empty (no `!= NULL`).
- `MIN SHOULD n` needs `n >= 1`. `SLICE` violations fail `QQL-VALIDATION-SLICE`.
- Placeholders bind scalars and list elements; use numeric literals inside geo shapes (`qql lint` rejects placeholder `lat`/`lon` with `QQL-VALIDATION-GEO`).
- Index filter paths you use often; nested array elements can be indexed with `WITH (nested = '<path>')` ([qql-ddl.md](qql-ddl.md)).
