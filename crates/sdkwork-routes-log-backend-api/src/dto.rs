//! DTOs for the log backend-api (`API_SPEC.md` §13: int64-as-string on the wire).

use sdkwork_log_core::{RequestLogRow, RequestLogStatusSummary};
use serde::{Deserialize, Serialize};

/// Offset list query for request logs.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct AdminLogListQuery {
    /// Accepted for contract compatibility with the standard list query shape;
    /// `log_request` rows are not environment-scoped.
    pub environment: Option<String>,
    pub tenant_id: Option<String>,
    pub trace_id: Option<String>,
    pub request_id: Option<String>,
    /// Path prefix filter: matches the exact path and every nested path under
    /// it (`/v1/chat` also matches `/v1/chat/completions`).
    pub path: Option<String>,
    pub api_surface: Option<String>,
    /// HTTP method filter (for example `GET`).
    pub method: Option<String>,
    pub operation_id: Option<String>,
    pub service: Option<String>,
    /// HTTP status code filter (`100..=599`).
    pub status: Option<i32>,
    /// HTTP status class filter (`2xx`, `3xx`, `4xx`, `5xx`); an exact inclusive
    /// code range. Rejected with a validation problem when unsupported.
    pub status_class: Option<String>,
    /// Inclusive lower bound on `duration_ms` (milliseconds).
    pub duration_min: Option<i64>,
    /// Inclusive upper bound on `duration_ms` (milliseconds).
    pub duration_max: Option<i64>,
    /// Inclusive `created_at` lower bound (epoch seconds).
    pub created_from: Option<i64>,
    /// Inclusive `created_at` upper bound (epoch seconds).
    pub created_to: Option<i64>,
    pub page: Option<i64>,
    pub page_size: Option<i64>,
    #[serde(alias = "limit")]
    pub limit: Option<i64>,
}

/// One request log row on the wire.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogRequestListItem {
    pub id: String,
    pub trace_id: String,
    pub request_id: String,
    pub tenant_id: Option<String>,
    pub user_id: Option<String>,
    /// Authenticated subject display-name snapshot captured at request time.
    /// The UI falls back to `userId` when unauthenticated / api-key requests
    /// carry no name.
    pub user_name: Option<String>,
    pub api_surface: String,
    pub path: String,
    pub method: String,
    pub operation_id: Option<String>,
    pub service: Option<String>,
    pub environment: Option<String>,
    pub auth_mode: Option<String>,
    pub status_code: Option<i32>,
    #[serde(with = "sdkwork_utils_rust::serde_int64::option", default)]
    pub duration_ms: Option<i64>,
    pub error_code: Option<i32>,
    pub failed_stage: Option<String>,
    /// Redacted query parameters (`k=v&k=[REDACTED]`).
    pub query_params: Option<String>,
    /// Allow-listed safe request headers as a JSON object string.
    pub request_headers: Option<String>,
    /// Masked client IP for display (`1.2.3.x`, IPv6 `/64` subnet). The raw
    /// address is never persisted or exposed (`DATABASE_SPEC.md` §18); the
    /// SHA-256 `client_ip_hash` stays internal for exact-match lookups.
    pub client_ip_masked: Option<String>,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub created_at: i64,
    #[serde(with = "sdkwork_utils_rust::serde_int64::option", default)]
    pub expires_at: Option<i64>,
}

impl LogRequestListItem {
    pub fn from_row(row: RequestLogRow) -> Self {
        Self {
            id: row.id,
            trace_id: row.record.trace_id,
            request_id: row.record.request_id,
            tenant_id: row.record.tenant_id,
            user_id: row.record.user_id,
            user_name: row.record.user_name,
            api_surface: row.record.api_surface.as_str().to_owned(),
            path: row.record.path,
            method: row.record.method,
            operation_id: row.record.operation_id,
            service: row.record.service,
            environment: row.record.environment,
            auth_mode: row.record.auth_mode,
            status_code: row.record.status_code.map(i32::from),
            duration_ms: row.record.duration_ms.map(|value| value as i64),
            error_code: row.record.error_code,
            failed_stage: row.record.failed_stage,
            query_params: row.record.query_params,
            request_headers: row.record.request_headers,
            client_ip_masked: row.record.client_ip_masked,
            created_at: row.created_at,
            expires_at: row.expires_at,
        }
    }
}

/// Full request log row on the wire, including the redacted request/response
/// bodies — served only by the detail endpoint so list responses stay lean.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogRequestDetailItem {
    #[serde(flatten)]
    pub summary: LogRequestListItem,
    /// Full redacted request body text (`[REDACTED]` replaces sensitive values).
    pub request_body: Option<String>,
    /// Full redacted response body text — same hygiene as `request_body`.
    pub response_body: Option<String>,
}

impl LogRequestDetailItem {
    pub fn from_row(row: RequestLogRow) -> Self {
        Self {
            request_body: row.record.request_body.clone(),
            response_body: row.record.response_body.clone(),
            summary: LogRequestListItem::from_row(row),
        }
    }
}

/// Resource envelope for the detail endpoint (`SdkWorkResourceResponse`).
#[derive(Debug, Clone, Serialize)]
pub struct LogRequestDetailEnvelope {
    pub item: LogRequestDetailItem,
}

/// One HTTP status class count served by `requestLogs.statusSummary.retrieve`.
#[derive(Debug, Clone, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LogStatusClassCount {
    /// Canonical class name (`2xx`, `3xx`, `4xx`, `5xx`).
    pub status_class: String,
    /// Number of matching rows in this class (`int64`-as-string on the wire).
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub count: i64,
}

/// Server-side status-class aggregate for `requestLogs.statusSummary.retrieve`.
///
/// Every field is produced by one SQL aggregate over the persisted rows matching
/// the request filters; no value is derived from a page sample. All four classes
/// are always present in ascending order, `unclassified` carries the rows whose
/// status code is absent or outside `200..=599`, and
/// `total = sum(count) + unclassified`.
#[derive(Debug, Clone, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LogStatusSummaryItem {
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub total: i64,
    pub status_classes: Vec<LogStatusClassCount>,
    #[serde(with = "sdkwork_utils_rust::serde_int64")]
    pub unclassified: i64,
}

impl LogStatusSummaryItem {
    pub fn from_summary(summary: RequestLogStatusSummary) -> Self {
        Self {
            total: summary.total,
            status_classes: summary
                .ordered_counts()
                .into_iter()
                .map(|(status_class, count)| LogStatusClassCount {
                    status_class: status_class.as_str().to_owned(),
                    count,
                })
                .collect(),
            unclassified: summary.unclassified,
        }
    }
}

/// Resource envelope for the status summary endpoint
/// (`SdkWorkResourceResponse`).
#[derive(Debug, Clone, Serialize)]
pub struct LogStatusSummaryEnvelope {
    pub item: LogStatusSummaryItem,
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdkwork_log_core::{LogApiSurface, RequestLogRecord};

    #[test]
    fn item_serializes_int64_as_string() {
        let item = LogRequestListItem::from_row(RequestLogRow {
            id: "id-1".to_owned(),
            record: RequestLogRecord {
                trace_id: "trace-1".to_owned(),
                request_id: "req-1".to_owned(),
                tenant_id: None,
                user_id: None,
                user_name: None,
                api_surface: LogApiSurface::BackendApi,
                path: "/backend/v3/api/log/request_logs".to_owned(),
                retention: None,
                method: "GET".to_owned(),
                operation_id: None,
                service: Some("svc-1".to_owned()),
                environment: Some("prod".to_owned()),
                auth_mode: Some("dual-token".to_owned()),
                status_code: Some(200),
                duration_ms: Some(42),
                error_code: None,
                failed_stage: None,
                query_params: Some("page=1".to_owned()),
                request_headers: None,
                client_ip_hash: None,
                client_ip_masked: Some("203.0.113.x".to_owned()),
                request_body: Some("{\"prompt\":\"hi\"}".to_owned()),
                response_body: None,
            },
            created_at: 1_700_000_000,
            expires_at: Some(1_700_086_400),
        });
        let json = serde_json::to_value(&item).expect("json");
        assert_eq!("1700000000", json["createdAt"].as_str().unwrap());
        assert_eq!("42", json["durationMs"].as_str().unwrap());
        assert_eq!("200", json["statusCode"].as_i64().unwrap().to_string());
        assert_eq!("trace-1", json["traceId"].as_str().unwrap());
        assert_eq!("svc-1", json["service"].as_str().unwrap());
        assert_eq!("prod", json["environment"].as_str().unwrap());
        assert_eq!("dual-token", json["authMode"].as_str().unwrap());
        assert_eq!("page=1", json["queryParams"].as_str().unwrap());
    }

    #[test]
    fn status_summary_serializes_int64_counts_as_strings() {
        let item = LogStatusSummaryItem::from_summary(RequestLogStatusSummary {
            total: 11,
            success: 6,
            redirection: 1,
            client_error: 2,
            server_error: 1,
            unclassified: 1,
        });
        let json = serde_json::to_value(&item).expect("json");
        assert_eq!("11", json["total"].as_str().unwrap());
        assert_eq!("1", json["unclassified"].as_str().unwrap());
        let classes = json["statusClasses"].as_array().expect("classes");
        assert_eq!(
            vec!["2xx", "3xx", "4xx", "5xx"],
            classes
                .iter()
                .map(|value| value["statusClass"].as_str().expect("class"))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            vec!["6", "1", "2", "1"],
            classes
                .iter()
                .map(|value| value["count"].as_str().expect("count"))
                .collect::<Vec<_>>()
        );
    }
}
