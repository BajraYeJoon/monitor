import { v } from "convex/values";
import { internalQuery, mutation } from "./_generated/server";
import { requireParent } from "./parent";

const DOMAIN = /^[a-z0-9]([a-z0-9-]*[a-z0-9])?(\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)+$/;

/** Normalize like the agent's `block::normalize`, but reject instead of silently dropping. */
function cleanDomains(raw: string[]): string[] {
  const out = new Set<string>();
  for (const value of raw) {
    const domain = value
      .trim()
      .toLowerCase()
      .replace(/^https?:\/\//, "")
      .split(/[/?#]/)[0]
      .replace(/^www\./, "")
      .replace(/\.$/, "");
    if (!domain) continue;
    if (!DOMAIN.test(domain)) throw new Error(`invalid domain: ${value}`);
    out.add(domain);
  }
  return [...out].slice(0, 500);
}

/** Agent poll target: the current live settings for one device. */
export const forDevice = internalQuery({
  args: { deviceId: v.string() },
  handler: async (ctx, { deviceId }) => {
    return await ctx.db
      .query("settings")
      .withIndex("by_device", (q) => q.eq("deviceId", deviceId))
      .unique();
  },
});

/**
 * Parent action from the phone. Every write bumps `revision`; the agent only applies a row when
 * the revision changes, so a poll loop cannot re-write /etc/hosts every 15 seconds.
 */
export const update = mutation({
  args: {
    parentKey: v.string(),
    deviceId: v.string(),
    paused: v.optional(v.boolean()),
    blockedDomains: v.optional(v.array(v.string())),
    collectSeconds: v.optional(v.number()),
  },
  handler: async (ctx, args) => {
    requireParent(args.parentKey);
    const existing = await ctx.db
      .query("settings")
      .withIndex("by_device", (q) => q.eq("deviceId", args.deviceId))
      .unique();

    const domains =
      args.blockedDomains !== undefined
        ? cleanDomains(args.blockedDomains)
        : existing?.blockedDomains;

    const base = {
      deviceId: args.deviceId,
      revision: (existing?.revision ?? 0) + 1,
      paused: args.paused ?? existing?.paused ?? false,
      collectSeconds: Math.min(Math.max(args.collectSeconds ?? existing?.collectSeconds ?? 60, 3), 3600),
      updatedAt: Date.now(),
    };
    const next = domains === undefined ? base : { ...base, blockedDomains: domains };

    if (existing) {
      await ctx.db.patch(existing._id, next);
    } else {
      await ctx.db.insert("settings", next);
    }
    return {
      revision: next.revision,
      paused: next.paused,
      blockedDomains: domains ?? [],
    };
  },
});
