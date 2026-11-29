import type { RequestLogStatusClassCount } from './request-log-status-class-count';

/** Server-side request-log aggregate for the active filters. All four status classes are always present in ascending order; `unclassified` counts rows whose status code is absent or outside 200..=599; `total = sum(statusClasses.count) + unclassified`. */
export interface RequestLogStatusSummary {
  statusClasses: RequestLogStatusClassCount[];
  total: string;
  unclassified: string;
}
