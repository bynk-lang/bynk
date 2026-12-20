// The sql-prefix track (#5492), slice 2: a `Sql` at run time.
//
// A `sql"…"` literal is constant text and the values its holes bind. It is kept as the text's chunks
// and the holes' values, each hole a neutral tagged value, until a call consumes it and the backend
// is known: the chunks are joined with that backend's placeholders (`?1`, `?2`, … for D1) and each
// value becomes that backend's own (`Text`, `Integer`, …). So a `Sql` can sit in a `const`, come out
// of a function or pass through a `let`, and the backend stays out of the query.
//
// The emitted types name `Sql` as an opaque `string`; this object stands behind that name, and only
// these two functions read it.

/** One hole's value, by what its static type bound it as. `opt` marks an `Option` of that value. */
export type __BynkSqlHole =
  | { readonly kind: "text" | "int" | "real" | "bool" | "decimal" | "instant" | "bytes"; readonly value: unknown; readonly opt?: boolean }
  | { readonly kind: "explicit"; readonly value: { readonly tag: string; readonly value?: unknown }; readonly opt?: boolean };

/** A `Sql`: `chunks.length === holes.length + 1`; a hole-free one is `{ chunks: [text], holes: [] }`. */
export type __BynkSql = { readonly chunks: readonly string[]; readonly holes: readonly __BynkSqlHole[] };

/** A backend's statement: the lowered text and the values bound to it, in order. */
export type __BynkSqlLowered = { readonly sql: string; readonly params: never[] };

const D1_VARIANT = {
  text: "Text",
  int: "Integer",
  real: "Real",
  bool: "Boolean",
  decimal: "Numeric",
  instant: "Timestamp",
  bytes: "Blob",
} as const;

/** The `Sql` of `chunks` and `holes`, as the opaque value the emitted code passes around. */
export function __bynkSql(chunks: readonly string[], holes: readonly __BynkSqlHole[]): unknown {
  return Object.freeze({ chunks: Object.freeze([...chunks]), holes: Object.freeze([...holes]) });
}

function lowerHole(h: __BynkSqlHole): { readonly tag: string; readonly value?: unknown } {
  let value: unknown = h.value;
  if (h.opt === true) {
    const o = value as { readonly tag: "Some"; readonly value: unknown } | { readonly tag: "None" };
    if (o.tag === "None") return { tag: "Null" };
    value = o.value;
  }
  if (h.kind === "explicit") return value as { readonly tag: string; readonly value?: unknown };
  return { tag: D1_VARIANT[h.kind], value };
}

/**
 * The statement `q` is for a backend, and the `SqlValue`s its holes bind. `d1` numbers its holes
 * `?1…`; `analytics` (Analytics Engine's SQL API, whose parameters are the same `SqlValue`s) `$1…`.
 */
export function __bynkSqlLower(q: unknown, backend: "d1" | "analytics"): __BynkSqlLowered {
  const mark = backend === "analytics" ? "$" : "?";
  const sql = q as __BynkSql;
  let text = "";
  for (let i = 0; i < sql.chunks.length; i += 1) {
    text += sql.chunks[i];
    if (i < sql.holes.length) text += `${mark}${i + 1}`;
  }
  return { sql: text, params: sql.holes.map(lowerHole) as never[] };
}

