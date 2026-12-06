import { cronJobs } from "convex/server";
import { internal } from "./_generated/api";

/**
 * Server-side expiry. Even if the laptop sleeps, or the child kills the agent, a window
 * cannot stay "active" past the agreed minutes.
 */
const crons = cronJobs();

crons.interval("expire monitoring sessions", { minutes: 5 }, internal.devices.expireStale, {});

export default crons;
