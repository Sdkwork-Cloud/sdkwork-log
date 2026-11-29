import type { RequestLogStatusSummary } from './request-log-status-summary';
import type { SdkWorkResourceData } from './sdk-work-resource-data';

/** Status-class aggregate response following the `SdkWorkApiResponse` envelope. */
export interface RequestLogStatusSummaryResponse {
  code: 0;
  data: unknown & SdkWorkResourceData & { item: RequestLogStatusSummary; };
  /** Server-owned request correlation id. */
  traceId: string;
}
