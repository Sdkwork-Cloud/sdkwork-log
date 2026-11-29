/** Server-side duration metrics for the active filters. `count` is the number of matching rows that recorded a duration. `avgDurationMs`, `maxDurationMs`, and `p95DurationMs` are present exactly when `count > 0`; an average over zero samples does not exist, so it is omitted instead of being published as 0. */
export interface RequestLogDurationSummary {
  /** Arithmetic mean recorded duration in milliseconds; omitted when count is 0. */
  avgDurationMs?: string;
  count: string;
  /** Largest recorded duration in milliseconds; omitted when count is 0. */
  maxDurationMs?: string;
  /** Nearest-rank p95 recorded duration in milliseconds; omitted when count is 0. */
  p95DurationMs?: string;
}
