import { v } from "convex/values";
import { internalMutation, query } from "./_generated/server";

export const eventValidator = v.object({
  id: v.string(),
  ts: v.number(),
  url: v.string(),
  title: v.string(),
  domain: v.string(),
  browser: v.string(),
  blocked: v.boolean(),
});

/**
 * Batched ingest. One function call per batch instead of one per visit, which is what keeps a
 * family on the free tier: ~600 visits/day is ~60 calls at batch-of-10 granularity.
 * Idempotent on (deviceId, eventId), so an agent retry after a timeout is harmless.
 */
export const ingestBatch = internalMutation({
  args: {
    deviceId: v.string(),
    events: v.array(eventValidator),
  },
  handler: async (ctx, { deviceId, events }) => {
    let inserted = 0;
    for (const event of events) {
      const existing = await ctx.db
        .query("events")
        .withIndex("by_device_event", (q) =>
          q.eq("deviceId", deviceId).eq("eventId", event.id),
        )
        .unique();
      if (existing) continue;

      await ctx.db.insert("events", {
        deviceId,
        eventId: event.id,
        ts: event.ts,
        url: event.url,
        title: event.title,
        domain: event.domain,
        browser: event.browser,
        blocked: event.blocked,
      });
      inserted += 1;
    }
    return { inserted, received: events.length };
  },
});

/**
 * Parent read. No dashboard: `npx convex run events:recent '{"deviceId":"..."}'`
 * or point any tiny client at it.
 */
export const recent = query({
  args: {
    deviceId: v.string(),
    since: v.optional(v.number()),
    limit: v.optional(v.number()),
  },
  handler: async (ctx, { deviceId, since, limit }) => {
    const take = Math.min(Math.max(limit ?? 200, 1), 1000);
    if (since === undefined) {
      return await ctx.db
        .query("events")
        .withIndex("by_device_ts", (q) => q.eq("deviceId", deviceId))
        .order("desc")
        .take(take);
    }
    return await ctx.db
      .query("events")
      .withIndex("by_device_ts", (q) =>
        q.eq("deviceId", deviceId).gte("ts", since),
      )
      .order("desc")
      .take(take);
  },
});

/** What the parent actually opens: "what did they see today", newest first. */
export const summary = query({
  args: { deviceId: v.string(), since: v.number() },
  handler: async (ctx, { deviceId, since }) => {
    const rows = await ctx.db
      .query("events")
      .withIndex("by_device_ts", (q) =>
        q.eq("deviceId", deviceId).gte("ts", since),
      )
      .collect();

    const domains = new Map<string, { domain: string; count: number; blocked: number }>();
    for (const row of rows) {
      const entry = domains.get(row.domain) ?? {
        domain: row.domain,
        count: 0,
        blocked: 0,
      };
      entry.count += 1;
      if (row.blocked) entry.blocked += 1;
      domains.set(row.domain, entry);
    }
    return {
      total: rows.length,
      blocked: rows.filter((row) => row.blocked).length,
      domains: [...domains.values()].sort((a, b) => b.count - a.count).slice(0, 25),
    };
  },
});
