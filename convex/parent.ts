/**
 * Prototype auth for the parent dashboard: one shared secret set with
 * `npx convex env set PARENT_KEY <long-random-string>`. Not accounts — just enough that a
 * public Vercel URL is not also a public view of the child's browsing. Replace with Convex
 * Auth before real use.
 */
export function isParent(key: string): boolean {
  const expected = process.env.PARENT_KEY;
  return Boolean(expected) && key === expected;
}

export function requireParent(key: string): void {
  if (!isParent(key)) throw new Error("unauthorized");
}
