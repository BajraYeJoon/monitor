import { httpRouter } from "convex/server";
import { httpAction } from "./_generated/server";
import { internal } from "./_generated/api";
import type { Id } from "./_generated/dataModel";

/**
 * The only surface the Rust agent talks to. Everything is one POST/GET, so the agent needs no
 * Convex SDK and no websocket. Auth is a shared secret: `npx convex env set GUARDIAN_KEY ...`.
 * HTTP actions hit `<deployment>.convex.site`, not `.convex.cloud`.
 */
const http = httpRouter();

function authorized(request: Request): boolean {
  const expected = process.env.GUARDIAN_KEY;
  if (!expected) return false;
  return request.headers.get("x-guardian-key") === expected;
}

function json(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: { "content-type": "application/json" },
  });
}

http.route({
  path: "/ingest",
  method: "POST",
  handler: httpAction(async (ctx, request) => {
    if (!authorized(request)) return new Response("unauthorized", { status: 401 });
    const body = (await request.json()) as {
      deviceId?: string;
      events?: Array<{
        id: string;
        ts: number;
        url: string;
        title: string;
        domain: string;
        browser: string;
        blocked: boolean;
      }>;
    };
    if (!body.deviceId || !Array.isArray(body.events)) {
      return json({ error: "deviceId and events are required" }, 400);
    }
    // Cap the batch so one request cannot blow the 1 MB action body limit.
    const events = body.events.slice(0, 200);
    const result = await ctx.runMutation(internal.events.ingestBatch, {
      deviceId: body.deviceId,
      events,
    });
    return json(result);
  }),
});

http.route({
  path: "/heartbeat",
  method: "POST",
  handler: httpAction(async (ctx, request) => {
    if (!authorized(request)) return new Response("unauthorized", { status: 401 });
    const body = (await request.json()) as {
      deviceId?: string;
      name?: string;
      platform?: string;
      agentVersion?: string;
      lastSeen?: number;
      sessionActive?: boolean;
      paused?: boolean;
      blockedHosts?: number;
      totalEvents?: number;
    };
    if (!body.deviceId) return json({ error: "deviceId is required" }, 400);

    await ctx.runMutation(internal.devices.heartbeat, {
      deviceId: body.deviceId,
      name: body.name ?? "unknown",
      platform: body.platform ?? "unknown",
      agentVersion: body.agentVersion ?? "0",
      lastSeen: body.lastSeen ?? Date.now(),
      sessionActive: Boolean(body.sessionActive),
      paused: Boolean(body.paused),
      blockedHosts: body.blockedHosts ?? 0,
      totalEvents: body.totalEvents ?? 0,
    });
    return json({ ok: true });
  }),
});

http.route({
  path: "/control",
  method: "GET",
  handler: httpAction(async (ctx, request) => {
    if (!authorized(request)) return new Response("unauthorized", { status: 401 });
    const deviceId = new URL(request.url).searchParams.get("deviceId");
    if (!deviceId) return json({ error: "deviceId is required" }, 400);

    const settings = await ctx.runQuery(internal.settings.forDevice, { deviceId });
    // `null` means "leave the agent's config alone"; the agent only applies real values.
    return json({
      revision: settings?.revision ?? 0,
      paused: settings?.paused ?? false,
      blockedDomains: settings?.blockedDomains ?? null,
      collectSeconds: settings?.collectSeconds ?? null,
    });
  }),
});

http.route({
  path: "/session",
  method: "GET",
  handler: httpAction(async (ctx, request) => {
    if (!authorized(request)) return new Response("unauthorized", { status: 401 });
    const deviceId = new URL(request.url).searchParams.get("deviceId");
    if (!deviceId) return json({ error: "deviceId is required" }, 400);

    const session = await ctx.runQuery(internal.sessions.latestForDevice, {
      deviceId,
    });
    if (!session || session.status !== "pending") return json(null);

    return json({
      id: session._id,
      minutes: session.minutes,
      status: session.status,
      note: session.note,
    });
  }),
});

http.route({
  path: "/session/ack",
  method: "POST",
  handler: httpAction(async (ctx, request) => {
    if (!authorized(request)) return new Response("unauthorized", { status: 401 });
    const body = (await request.json()) as {
      deviceId?: string;
      sessionId?: string;
      accepted?: boolean;
    };
    if (!body.deviceId || !body.sessionId) {
      return json({ error: "deviceId and sessionId are required" }, 400);
    }

    const status = await ctx.runMutation(internal.sessions.ack, {
      deviceId: body.deviceId,
      sessionId: body.sessionId as Id<"sessions">,
      accepted: Boolean(body.accepted),
    });
    return json({ status });
  }),
});

export default http;
