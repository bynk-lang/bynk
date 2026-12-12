// @ts-check
//! Print the Pagefind version the blog publishes, from its `pagefind-entry.json`, for the
//! "Pagefind matches the blog's" checks in `ci.yml` and `deploy-site.yml`.
//!
//!   node scripts/blog-pagefind-version.mjs <url>
//!
//! Exits non-zero (and prints nothing) when the file cannot be read or has no version, so a caller
//! can warn rather than fail. It uses Node's own `fetch` (20 s limit) instead of `curl … | node`,
//! so no workflow step downloads data into an interpreter through a pipe (OpenSSF Scorecard's
//! PinnedDependencies check flags that shape).

const url = process.argv[2];
if (!url) {
  console.error("usage: node scripts/blog-pagefind-version.mjs <url>");
  process.exit(2);
}
try {
  const response = await fetch(url, { signal: AbortSignal.timeout(20_000) });
  if (!response.ok) process.exit(1);
  const { version } = await response.json();
  if (typeof version !== "string" || version === "") process.exit(1);
  process.stdout.write(version);
} catch {
  process.exit(1);
}
