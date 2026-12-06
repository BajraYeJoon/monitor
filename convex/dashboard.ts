import { v } from "convex/values";
import { query } from "./_generated/server";
import { isParent } from "./parent";

/**
 * One reactive query for the whole phone screen: device, settings, summary, recent events and
 * sessions. Convex re-runs it and pushes the new result whenever any of those tables change —
 * the browser never polls and nothing has to be "triggered".
 */
export const snapshot = query({
  args: {
    parentKey: v.string(),
    deviceId: v.string(),
    since: v.number(),
  },
  handler: async (ctx, { parentKey, deviceId, since }) => {
    if (!isParent(parentKey)) return null;

    const device = await ctx.db
      .query("devices")
      .withIndex("by_device", (q) => q.eq("deviceId", deviceId))
      .unique();

    const settings = await ctx.db
      .query("settings")
      .withIndex("by_device", (q) => q.eq("deviceId", deviceId))
      .unique();

    const events = await ctx.db
      .query("events")
      .withIndex("by_device_ts", (q) => q.eq("deviceId", deviceId).gte("ts", since))
      .order("desc")
      .take(300);

    const sessions = await ctx.db
      .query("sessions")
      .withIndex("by_device_requested", (q) => q.eq("deviceId", deviceId))
      .order("desc")
      .take(10);

    const now = Date.now();
    const activeSession = sessions.find((s) => s.status === "active" && s.endsAt > now) ?? null;

    const domains = new Map<string, { domain: string; count: number; blocked: number }>();
    for (const row of events) {
      const entry = domains.get(row.domain) ?? { domain: row.domain, count: 0, blocked: 0 };
      entry.count += 1;
      if (row.blocked) entry.blocked += 1;
      domains.set(row.domain, entry);
    }

    return {
      now,
      device,
      settings,
      events: events.slice(0, 100),
      sessions,
      activeSession,
      summary: {
        total: events.length,
        blocked: events.filter((row) => row.blocked).length,
        domains: [...domains.values()].sort((a, b) => b.count - a.count).slice(0, 8),
      },
    };
  },
});
