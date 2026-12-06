import { v } from "convex/values";
import { internalMutation, query } from "./_generated/server";

/**
 * Heartbeat upsert. One row per device, so "is it on / when was it last seen" is one read.
 * 5-minute heartbeats = 8,640 calls/month per child, ~1% of the free tier.
 */
export const heartbeat = internalMutation({
  args: {
    deviceId: v.string(),
    name: v.string(),
    platform: v.string(),
    agentVersion: v.string(),
    lastSeen: v.number(),
    sessionActive: v.boolean(),
    paused: v.boolean(),
    blockedHosts: v.number(),
    totalEvents: v.number(),
  },
  handler: async (ctx, args) => {
    const existing = await ctx.db
      .query("devices")
      .withIndex("by_device", (q) => q.eq("deviceId", args.deviceId))
      .unique();

    if (existing) {
      await ctx.db.patch(existing._id, args);
      return existing._id;
    }
    return await ctx.db.insert("devices", args);
  },
});

export const list = query({
  args: {},
  handler: async (ctx) => {
    const devices = await ctx.db.query("devices").collect();
    const now = Date.now();
    return devices.map((device) => ({
      ...device,
      // 15 minutes of silence means the agent is not running.
      online: now - device.lastSeen < 15 * 60 * 1000,
    }));
  },
});

/**
 * Expire windows server-side. Schedule with a cron every 5 minutes so a session cannot
 * outlive its agreed duration even if the laptop is asleep and the agent never ticks.
 */
export const expireStale = internalMutation({
  args: {},
  handler: async (ctx) => {
    const now = Date.now();
    const active = await ctx.db
      .query("sessions")
      .withIndex("by_status", (q) => q.eq("status", "active"))
      .collect();
    for (const session of active) {
      if (session.endsAt <= now) {
        await ctx.db.patch(session._id, { status: "ended" });
      }
    }
  },
});
