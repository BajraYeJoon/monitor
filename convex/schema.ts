import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";

export default defineSchema({
  devices: defineTable({
    deviceId: v.string(),
    name: v.string(),
    platform: v.string(),
    agentVersion: v.string(),
    lastSeen: v.number(),
    sessionActive: v.boolean(),
    paused: v.optional(v.boolean()),
    blockedHosts: v.number(),
    totalEvents: v.number(),
  }).index("by_device", ["deviceId"]),

  events: defineTable({
    deviceId: v.string(),
    // Agent-side visit id (browser:profileHash:rowId) so retries cannot duplicate rows.
    eventId: v.string(),
    ts: v.number(),
    url: v.string(),
    title: v.string(),
    domain: v.string(),
    browser: v.string(),
    blocked: v.boolean(),
  })
    .index("by_device_ts", ["deviceId", "ts"])
    .index("by_device_event", ["deviceId", "eventId"]),

  // Parent-owned live controls. `revision` changes on every write so the agent can apply
  // only what changed instead of rewriting the hosts file on every poll.
  settings: defineTable({
    deviceId: v.string(),
    revision: v.number(),
    paused: v.boolean(),
    // Optional on purpose: a row created by the pause toggle must not mean "block nothing".
    blockedDomains: v.optional(v.array(v.string())),
    collectSeconds: v.number(),
    updatedAt: v.number(),
  }).index("by_device", ["deviceId"]),

  // One row per requested window. The agent polls for `pending`, the child accepts,
  // and the row becomes `active` until endsAt.
  sessions: defineTable({
    deviceId: v.string(),
    status: v.union(v.literal("pending"), v.literal("active"), v.literal("ended")),
    minutes: v.number(),
    note: v.string(),
    requestedAt: v.number(),
    acceptedAt: v.number(),
    endsAt: v.number(),
  })
    .index("by_device_requested", ["deviceId", "requestedAt"])
    .index("by_status", ["status"]),
});
