/** "14:05", or with the day when it wasn't today. */
export function clock(at: string): string {
  const when = new Date(at);
  const time = when.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  return when.toDateString() === new Date().toDateString()
    ? time
    : `${when.toLocaleDateString()}, ${time}`;
}

/** "1m 5s" */
const spent = (secs: number) =>
  `${secs >= 60 ? `${Math.floor(secs / 60)}m ` : ""}${secs % 60}s`;

/** How long something has taken, beside how long it usually takes. Both are rounded, because the
 *  second is a guess from earlier cases. Nothing in the first two seconds. */
export function elapsed(ms: number, expectedMs?: number): string {
  const secs = Math.max(0, Math.floor(ms / 1000));
  if (secs < 2) return "";
  if (!expectedMs) return spent(secs);
  const usual =
    expectedMs < 90_000
      ? `about ${Math.max(5, Math.round(expectedMs / 5000) * 5)}s`
      : `about ${Math.round(expectedMs / 60_000)} min`;
  return ms <= expectedMs ? `${spent(secs)} of ${usual}` : `${spent(secs)}, usually ${usual}`;
}
