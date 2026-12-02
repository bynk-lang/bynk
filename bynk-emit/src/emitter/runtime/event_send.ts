// Durable event delivery slice 4b (#3898): a publisher sends each event it emitted to every
// subscriber's event queue, as one signed #3899 message per (event, subscriber queue). The message is
// signed under the edge key to the subscriber's context (`BYNK_CALL_TO_<SUBSCRIBER>`, the key the
// subscriber verifies under as `BYNK_CALL_FROM_<PUBLISHER>`), names the subscriber queue's deployed
// name (so a message moved to another queue does not verify), and carries the event's `eventId` as its
// id (so the subscriber's claim of `consumer + queue + id` absorbs a repeat, D11).

import { EDGE_TO_PREFIX, edgeKeyOf } from "./boundary.ts";
import { deployedEnvironment, qualifyEventQueue } from "./queue_admit.ts";
import { signQueueMessage, type SignedQueueEnvelope } from "./queue_signing.ts";
import type { QueueProducer } from "./storage.ts";

/** The var `bynk deploy` carries in the Worker's config: the routing table, as JSON. */
export const EVENT_ROUTES_VAR = "__BYNK_EVENT_ROUTES";

/** The prefix of every producer binding to a subscriber's event queue. A route names a binding by
 * it, so a table cannot point a send at any other binding of the Worker. */
export const EVENT_QUEUE_BINDING_PREFIX = "__BYNK_EVQ_";

/** One subscriber's event queue, as the publisher's routing table knows it (compile time). */
export interface EventRoute {
  /** The Worker's producer binding to the queue (`__BYNK_EVQ_…`). */
  readonly binding: string;
  /** The queue's name in the `default` environment (`bynk-ev-…`); qualified at run time. */
  readonly queue: string;
  /** The subscriber's context: whose edge key signs the message. */
  readonly context: string;
  /** D6 (slice 6): the subscriber's pattern and `via schema` guard, when it has one. The publisher
   * sends only an event the guard accepts; the subscriber's own handler-side guard stays. */
  readonly guard?: RouteGuard;
}

/** The subscriber's guard, as the routing table carries it. The payload is the event's wire form
 * (what `__serialise_<Event>` wrote), so a test names the wire key. `when` is the pattern's field
 * tests, every one of which must hold: `int`, `str` and `bool` compare the field's value; `tag`
 * compares the field's discriminator key (`[field, "tag", discriminant, variant]`: `kind` by
 * default) with the variant's wire name. `schema` is the inclusive `via schema` range of the
 * envelope's version. */
export interface RouteGuard {
  readonly when?: ReadonlyArray<
    | readonly [string, "int" | "str" | "bool", number | string | boolean]
    | readonly [string, "tag", string, string]
  >;
  readonly schema?: readonly [number | null, number | null];
}

/** Whether `route`'s subscriber would accept `event`: the same test its handler-side guard makes. */
export function routeAccepts(route: EventRoute, event: SendableEvent): boolean {
  const guard = route.guard;
  if (guard === undefined) return true;
  const payload = (event.payload ?? {}) as Record<string, unknown>;
  for (const test of guard.when ?? []) {
    const field = payload[test[0]];
    if (test[1] === "tag") {
      if ((field as Record<string, unknown> | null | undefined)?.[test[2]] !== test[3]) return false;
    } else if (field !== test[2]) {
      return false;
    }
  }
  if (guard.schema !== undefined) {
    const [lo, hi] = guard.schema;
    const version = event.envelope.schemaVersion;
    if ((lo !== null && version < lo) || (hi !== null && version > hi)) return false;
  }
  return true;
}

/** The routing table: each publishing context's events, and the queues each goes to. A Worker group
 * holds several publishers, so the table is keyed by the publisher first. */
export type EventRoutes = Readonly<Record<string, Readonly<Record<string, readonly EventRoute[]>>>>;

const parsedRoutes = new Map<string, EventRoutes>();

/** The routing table in `env`: the JSON of [`EVENT_ROUTES_VAR`]. No table (a Worker that publishes to
 * no subscriber) routes nothing; one that does not parse is the Worker's own defect and says so. */
export function eventRoutesOf(env: unknown): EventRoutes {
  const raw = env !== null && typeof env === "object" ? (env as Record<string, unknown>)[EVENT_ROUTES_VAR] : undefined;
  if (typeof raw !== "string") return typeof raw === "object" && raw !== null ? (raw as EventRoutes) : {};
  const known = parsedRoutes.get(raw);
  if (known !== undefined) return known;
  const parsed = JSON.parse(raw) as EventRoutes;
  parsedRoutes.set(raw, parsed);
  return parsed;
}

export interface SendableEvent {
  readonly type: string;
  readonly payload: unknown;
  readonly envelope: {
    readonly eventId: string;
    readonly publisherId: string;
    readonly emittedAt: number;
    readonly schemaVersion: number;
    readonly trace?: string;
  };
}

/** The fault of a service handler whose send did not reach a subscriber's queue, after the retries. */
export class EventSendFailed extends Error {
  readonly eventTypes: ReadonlyArray<string>;
  readonly queue: string;
  constructor(eventTypes: ReadonlyArray<string>, queue: string, cause: unknown) {
    super(`EventSendFailed: ${eventTypes.join(", ")} did not reach queue ${queue}: ${String(cause)}`);
    this.name = "EventSendFailed";
    this.eventTypes = eventTypes;
    this.queue = queue;
  }
}

/** A send is retried twice, after 100 ms and then 400 ms (D1). The time a message has waited is not
 * part of its signature: the same message, the same `ts`, is sent again. */
export const EVENT_SEND_RETRY_DELAYS_MS: readonly number[] = [100, 400];

/** `sendBatch` takes at most 100 messages and 256 KB per call. */
export const EVENT_SEND_BATCH_MAX_MESSAGES = 100;
export const EVENT_SEND_BATCH_MAX_BYTES = 256 * 1024;

const encoder = new TextEncoder();

interface Outgoing {
  readonly event: SendableEvent;
  readonly binding: string;
  readonly type: string;
  readonly message: SignedQueueEnvelope;
  readonly bytes: number;
}

/** Split one queue's messages into `sendBatch` calls within the platform's limits. */
export function chunkForSendBatch<T extends { readonly bytes: number }>(messages: readonly T[]): T[][] {
  const chunks: T[][] = [];
  let current: T[] = [];
  let bytes = 0;
  for (const m of messages) {
    if (current.length > 0 && (current.length >= EVENT_SEND_BATCH_MAX_MESSAGES || bytes + m.bytes > EVENT_SEND_BATCH_MAX_BYTES)) {
      chunks.push(current);
      current = [];
      bytes = 0;
    }
    current.push(m);
    bytes += m.bytes;
  }
  if (current.length > 0) chunks.push(current);
  return chunks;
}

export interface SendOptions {
  /** The clock in milliseconds; the real one unless a test supplies one. */
  readonly now?: () => number;
  /** The wait between attempts; the real timer unless a test supplies one. */
  readonly sleep?: (ms: number) => Promise<void>;
}

/** What `deliverEvents` did: each event's routes (by producer binding) its message reached, and the failures. */
export interface DeliveryReport {
  readonly reached: ReadonlyMap<SendableEvent, readonly string[]>;
  readonly failures: readonly EventSendFailed[];
}

export interface DeliverOptions extends SendOptions {
  /** Routes a message already reached (an outbox row's `sent`): not sent to again. */
  readonly alreadySent?: (event: SendableEvent, binding: string) => boolean;
}

/** The routes (producer bindings) `event` goes to in `env`'s routing table: its type's subscribers
 * whose guard accepts it (D6), so an excluded subscriber's queue gets no message. */
export function routesOf(env: unknown, event: SendableEvent): readonly EventRoute[] {
  return (eventRoutesOf(env)[event.envelope.publisherId]?.[event.type] ?? []).filter((route) => routeAccepts(route, event));
}

/**
 * Send `events` to every route their type has in `routes`, and report which routes each reached. All
 * queues are sent to concurrently, one or more `sendBatch` calls each. A failure after its retries
 * is reported, not thrown, and the others have still been attempted, so a failure never hides a
 * delivery: the outbox (slice 5) resends only what a report did not reach.
 */
export async function deliverEvents(
  env: unknown,
  events: readonly SendableEvent[],
  options: DeliverOptions = {},
): Promise<DeliveryReport> {
  const now = options.now ?? Date.now;
  const sleep = options.sleep ?? ((ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms)));
  const environment = deployedEnvironment(env);
  const ts = Math.floor(now() / 1000);
  const byQueue = new Map<string, { route: EventRoute; queue: string; messages: Outgoing[] }>();
  const failures: EventSendFailed[] = [];
  const reached = new Map<SendableEvent, string[]>();
  for (const event of events) {
    for (const route of routesOf(env, event)) {
      if (options.alreadySent?.(event, route.binding) === true) continue;
      const queue = qualifyEventQueue(environment, route.queue);
      const key = edgeKeyOf(env, EDGE_TO_PREFIX, route.context);
      if (!route.binding.startsWith(EVENT_QUEUE_BINDING_PREFIX)) {
        failures.push(new EventSendFailed([event.type], route.queue, `binding ${route.binding} is not an event queue binding`));
        continue;
      }
      if (queue === undefined || key === undefined) {
        failures.push(new EventSendFailed([event.type], route.queue, key === undefined ? `${EDGE_TO_PREFIX} key for ${route.context} is not set` : "the queue name does not fit the environment"));
        continue;
      }
      const message = await signQueueMessage(key, { from: event.envelope.publisherId, id: event.envelope.eventId, ts, queue, body: event });
      const entry = byQueue.get(route.binding) ?? { route, queue, messages: [] };
      entry.messages.push({ event, binding: route.binding, type: event.type, message, bytes: encoder.encode(JSON.stringify(message)).length });
      byQueue.set(route.binding, entry);
    }
  }
  const sends: Promise<void>[] = [];
  for (const { route, queue, messages } of byQueue.values()) {
    const producer = (env as Record<string, QueueProducer | undefined>)[route.binding];
    for (const chunk of chunkForSendBatch(messages)) {
      sends.push(
        sendChunk(producer, route, queue, chunk, sleep).then(
          () => {
            for (const m of chunk) reached.set(m.event, [...(reached.get(m.event) ?? []), m.binding]);
          },
          (e: unknown) => {
            failures.push(e instanceof EventSendFailed ? e : new EventSendFailed(chunk.map((m) => m.type), queue, e));
          },
        ),
      );
    }
  }
  await Promise.all(sends);
  return { reached, failures };
}

/**
 * Send `events` to every route their type has. Rejects with `EventSendFailed` when a call still fails
 * after its retries; the others have still been attempted, so a failure never hides a delivery.
 */
export async function sendEvents(
  env: unknown,
  events: readonly SendableEvent[],
  options: SendOptions = {},
): Promise<void> {
  const { failures } = await deliverEvents(env, events, options);
  if (failures.length > 0) throw failures[0];
}

async function sendChunk(
  producer: QueueProducer | undefined,
  route: EventRoute,
  queue: string,
  chunk: readonly Outgoing[],
  sleep: (ms: number) => Promise<void>,
): Promise<void> {
  if (producer === undefined) throw new EventSendFailed(chunk.map((m) => m.type), queue, `binding ${route.binding} is not set`);
  let last: unknown;
  for (let attempt = 0; attempt <= EVENT_SEND_RETRY_DELAYS_MS.length; attempt++) {
    if (attempt > 0) await sleep(EVENT_SEND_RETRY_DELAYS_MS[attempt - 1]);
    try {
      await producer.sendBatch(chunk.map((m) => ({ body: m.message, contentType: "json" as const })));
      return;
    } catch (e) {
      last = e;
    }
  }
  throw new EventSendFailed(chunk.map((m) => m.type), queue, last);
}

/**
 * The agent's send, after its commit (slice 4b: still at most once; the outbox is slice 5). A failure
 * cannot fail the handler that already committed, so it is logged, with the events it lost.
 */
export async function sendEventsAfterCommit(env: unknown, events: readonly SendableEvent[]): Promise<void> {
  try {
    await sendEvents(env, events);
  } catch (e) {
    console.error("EventSend failed after commit", {
      error: String(e),
      events: events.map((event) => ({ type: event.type, eventId: event.envelope.eventId })),
    });
  }
}

// #1653: the `__` aliases emitted code imports.
export { sendEvents as __bynkSendEvents, sendEventsAfterCommit as __bynkSendEventsAfterCommit };
