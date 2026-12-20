// The sql-prefix track (#5492), slice 2: a `Sql` at run time.
//
// A `sql"…"` literal is constant text and the values its holes bind. It is kept as the text's chunks
// and the holes' values, each hole a neutral tagged value, until a call consumes it and the backend
// is known: the chunks are joined with that backend's placeholders (`?1` for D1, `$1` for Postgres, `?` for MySQL) and each
// value becomes that backend's own (`Text`, `PgText`, `MySqlText`, …). So a `Sql` can sit in a `const`, come out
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

/**
 * The backends a `Sql` is lowered for: `d1`, `pg` (Postgres), `mysql` and `analytics` (Analytics
 * Engine's SQL API, which numbers its holes `$1…` and binds the same `SqlValue`s as D1).
 */
export type __BynkSqlBackend = "d1" | "pg" | "mysql" | "analytics";

/** The variant each kind of hole binds as, per backend. */
const VARIANT = {
  d1: {
    text: "Text",
    int: "Integer",
    real: "Real",
    bool: "Boolean",
    decimal: "Numeric",
    instant: "Timestamp",
    bytes: "Blob",
    null: "Null",
  },
  pg: {
    text: "PgText",
    int: "PgInteger",
    real: "PgReal",
    bool: "PgBoolean",
    decimal: "PgNumeric",
    instant: "PgTimestamp",
    bytes: "PgBytea",
    null: "PgNull",
  },
  analytics: {
    text: "Text",
    int: "Integer",
    real: "Real",
    bool: "Boolean",
    decimal: "Numeric",
    instant: "Timestamp",
    bytes: "Blob",
    null: "Null",
  },
  mysql: {
    text: "MySqlText",
    int: "MySqlInteger",
    real: "MySqlReal",
    bool: "MySqlBoolean",
    decimal: "MySqlDecimal",
    instant: "MySqlTimestamp",
    bytes: "MySqlBytes",
    null: "MySqlNull",
  },
} as const;

/** The backend a hand-written value's variant belongs to. */
function familyOf(tag: string): "d1" | "pg" | "mysql" {
  if (tag.startsWith("MySql")) return "mysql";
  if (tag.startsWith("Pg")) return "pg";
  return "d1";
}

const VALUE_TYPE = { d1: "SqlValue", pg: "PgValue", mysql: "MySqlValue", analytics: "SqlValue" } as const;

/** The placeholder for the `n`th parameter (counting from 1). */
function placeholder(backend: __BynkSqlBackend, n: number): string {
  switch (backend) {
    case "d1":
      return "?" + n;
    case "pg":
    case "analytics":
      return "$" + n;
    case "mysql":
      return "?";
  }
}

/** The `Sql` of `chunks` and `holes`, as the opaque value the emitted code passes around. */
export function __bynkSql(chunks: readonly string[], holes: readonly __BynkSqlHole[]): unknown {
  return Object.freeze({ chunks: Object.freeze([...chunks]), holes: Object.freeze([...holes]) });
}

function lowerHole(h: __BynkSqlHole, backend: __BynkSqlBackend, n: number): { readonly tag: string; readonly value?: unknown } {
  const variants = VARIANT[backend];
  let value: unknown = h.value;
  if (h.opt === true) {
    const o = value as { readonly tag: "Some"; readonly value: unknown } | { readonly tag: "None" };
    if (o.tag === "None") return { tag: variants.null };
    value = o.value;
  }
  if (h.kind === "explicit") {
    const v = value as { readonly tag: string; readonly value?: unknown };
    const own = familyOf(v.tag);
    // The checker admits a hand-written value only in a literal whose consumer it sees, and
    // refuses it there when the backends differ, so this cannot fire for a program that compiled.
    if (own !== (backend === "analytics" ? "d1" : backend)) {
      throw new Error(
        "bynk internal error: a hand-written value reached a statement of another backend: hole " + n + " is a " + VALUE_TYPE[own] + " (" + v.tag + "), which binds only in a statement of its own backend, and this statement is for " + VALUE_TYPE[backend],
      );
    }
    return v;
  }
  return { tag: variants[h.kind], value };
}

/** The statement `q` is for `backend`: its text with that backend's placeholders, and the values its holes bind. */
export function __bynkSqlLower(q: unknown, backend: __BynkSqlBackend): __BynkSqlLowered {
  const sql = q as __BynkSql;
  let text = "";
  for (let i = 0; i < sql.chunks.length; i += 1) {
    text += sql.chunks[i];
    if (i < sql.holes.length) text += placeholder(backend, i + 1);
  }
  return { sql: text, params: sql.holes.map((h, i) => lowerHole(h, backend, i + 1)) as never[] };
}

