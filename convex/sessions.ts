import { v } from "convex/values";
import { internalMutation, internalQuery, mutation, query } from "./_generated/server";
import { requireParent } from "./parent";

/** Parent action: open a pending window. Nothing is visible until the child accepts it. */
export const request = mutation({
  args: {
    parentKey: v.string(),
    deviceId: v.string(),
    minutes: v.number(),
    note: v.optional(v.string()),
  },
  handler: async (ctx, { parentKey, deviceId, minutes, note }) => {
    requireParent(parentKey);
    if (minutes < 1 || minutes > 24 * 60) {
      throw new Error("minutes must be between 1 and 1440");
    }
    const now = Date.now();
    return await ctx.db.insert("sessions", {
      deviceId,
      status: "pending",
      minutes,
      note: note ?? "",
      requestedAt: now,
      acceptedAt: 0,
      endsAt: 0,
    });
  },
});

/** Agent action: accept or decline. `endsAt` is computed server-side, so a tuned clock cannot extend it. */
export const ack = internalMutation({
  args: {
    deviceId: v.string(),
    sessionId: v.id("sessions"),
    accepted: v.boolean(),
  },
  handler: async (ctx, { deviceId, sessionId, accepted }) => {
    const session = await ctx.db.get(sessionId);
    if (!session || session.deviceId !== deviceId) {
      throw new Error("session does not belong to this device");
    }
    if (session.status !== "pending") return session.status;

    const now = Date.now();
    if (accepted) {
      await ctx.db.patch(sessionId, {
        status: "active",
        acceptedAt: now,
        endsAt: now + session.minutes * 60_000,
      });
      return "active";
    }
    await ctx.db.patch(sessionId, { status: "ended", endsAt: now });
    return "ended";
  },
});

/** Parent action: end early. */
export const end = mutation({
  args: { parentKey: v.string(), sessionId: v.id("sessions") },
  handler: async (ctx, { parentKey, sessionId }) => {
    requireParent(parentKey);
    const session = await ctx.db.get(sessionId);
    if (!session) return null;
    await ctx.db.patch(sessionId, {
      status: "ended",
      endsAt: session.endsAt || Date.now(),
    });
    return null;
  },
});

/** Agent poll target: the newest window for this device. */
export const latestForDevice = internalQuery({
  args: { deviceId: v.string() },
  handler: async (ctx, { deviceId }) => {
    return await ctx.db
      .query("sessions")
      .withIndex("by_device_requested", (q) => q.eq("deviceId", deviceId))
      .order("desc")
      .first();
  },
});

/** Parent read: history of windows for one child. */
export const forDevice = query({
  args: { deviceId: v.string(), limit: v.optional(v.number()) },
  handler: async (ctx, { deviceId, limit }) => {
    return await ctx.db
      .query("sessions")
      .withIndex("by_device_requested", (q) => q.eq("deviceId", deviceId))
      .order("desc")
      .take(Math.min(limit ?? 20, 100));
  },
});
