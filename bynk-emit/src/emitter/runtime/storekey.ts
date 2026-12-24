// #5600: reading a stored `Map`'s non-scalar key back, for a `migrate from` step.
//
// An entry of a `store Map` whose key is not a `String` or an `Int` is stored under the key's
// canonical encoding (`__bynkKeyEncode` in `keys.ts`). That text is JSON of the key's in-memory
// form, except that a `Decimal` is `"d:<text>"` and `Bytes` is a hex string. Both look like any other
// string, so the encoding is read back by the key's declared type: the emitter passes its shape.
import { __bynkBytesFromHex } from "./bytes.ts";
import { __bynkDecimalParse } from "./decimal.ts";
import type { JsonValue } from "./boundary.ts";
import type { Option } from "./result.ts";

/**
 * Where a key type holds a `Decimal` (`d`) or `Bytes` (`b`). `v` is a value its JSON already is; `l`
 * a `List`; `f` a record's fields; `t` a sum's payloads by variant (an `Option` is one); `n` a named
 * type in the table beside the shape, which lets a recursive type refer to itself.
 */
export type StoreKeyShape =
  | "v"
  | "d"
  | "b"
  | { readonly l: StoreKeyShape }
  | { readonly f: { readonly [field: string]: StoreKeyShape } }
  | { readonly t: { readonly [variant: string]: { readonly [field: string]: StoreKeyShape } } }
  | { readonly n: string };

export type StoreKeyTypes = { readonly [name: string]: StoreKeyShape };

function some<T>(o: Option<T>): T {
  if (o.tag === "None") throw new TypeError("not a stored key");
  return o.value;
}

function fields(v: object, shapes: { readonly [field: string]: StoreKeyShape }, types: StoreKeyTypes): object {
  const out: { [k: string]: unknown } = { ...v };
  for (const [name, shape] of Object.entries(shapes)) {
    if (Object.hasOwn(out, name)) out[name] = revive(out[name], shape, types);
  }
  return out;
}

function revive(v: unknown, shape: StoreKeyShape, types: StoreKeyTypes): unknown {
  if (shape === "v") return v;
  if (shape === "d") {
    if (typeof v !== "string" || !v.startsWith("d:")) throw new TypeError("not a stored key");
    return some(__bynkDecimalParse(v.slice(2)));
  }
  if (shape === "b") {
    if (typeof v !== "string") throw new TypeError("not a stored key");
    return some(__bynkBytesFromHex(v));
  }
  if ("n" in shape) return revive(v, types[shape.n], types);
  if (typeof v !== "object" || v === null) throw new TypeError("not a stored key");
  if ("l" in shape) return (v as unknown[]).map((x) => revive(x, shape.l, types));
  if ("f" in shape) return fields(v, shape.f, types);
  return fields(v, shape.t[(v as { tag: string }).tag] ?? {}, types);
}

/**
 * The wire form of the key stored as `enc`: its in-memory value, through the key type's own
 * serialiser. The step's decoder then checks it like any other old value. A key that cannot be read
 * faults here, never naming it.
 */
export function storeKeyWire(
  enc: string,
  shape: StoreKeyShape,
  types: StoreKeyTypes,
  serialise: (key: never) => JsonValue,
): JsonValue {
  try {
    return serialise(revive(JSON.parse(enc), shape, types) as never);
  } catch {
    throw new Error("a stored `Map` key could not be read as its declared type");
  }
}

// #1653: the `__` aliases emitted code imports.
export { storeKeyWire as __bynkStoreKeyWire };
