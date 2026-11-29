//! Offset-mode list query, page result, and status-class aggregate
//! (`PAGINATION_SPEC.md`).

use crate::record::{LogApiSurface, RequestLogRow};
use std::fmt;

pub const DEFAULT_LIST_PAGE_SIZE: i64 = 20;
pub const MAX_LIST_PAGE_SIZE: i64 = 200;

/// HTTP status class filter bucket (`2xx` / `3xx` / `4xx` / `5xx`).
///
/// A class is the contiguous inclusive code range `200..=299`, `300..=399`,
/// `400..=499`, and `500..=599`; `1xx` and rows without a status code are not
/// members of any published class. Store implementations push the range to SQL
/// (`status_code BETWEEN lower AND upper`) so filtering never happens in memory.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum HttpStatusClass {
    Success,
    Redirection,
    ClientError,
    ServerError,
}

impl HttpStatusClass {
    /// Every status class in ascending code order.
    pub const ALL: [Self; 4] = [
        Self::Success,
        Self::Redirection,
        Self::ClientError,
        Self::ServerError,
    ];

    /// Canonical lowercase wire form (`2xx`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Success => "2xx",
            Self::Redirection => "3xx",
            Self::ClientError => "4xx",
            Self::ServerError => "5xx",
        }
    }

    /// Parses a canonical wire form; anything else (including `1xx`) is rejected.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "2xx" => Some(Self::Success),
            "3xx" => Some(Self::Redirection),
            "4xx" => Some(Self::ClientError),
            "5xx" => Some(Self::ServerError),
            _ => None,
        }
    }

    /// Inclusive lower bound of the class (`200`, `300`, `400`, `500`).
    pub fn lower_bound(self) -> u16 {
        match self {
            Self::Success => 200,
            Self::Redirection => 300,
            Self::ClientError => 400,
            Self::ServerError => 500,
        }
    }

    /// Inclusive upper bound of the class (`299`, `399`, `499`, `599`).
    pub fn upper_bound(self) -> u16 {
        match self {
            Self::Success => 299,
            Self::Redirection => 399,
            Self::ClientError => 499,
            Self::ServerError => 599,
        }
    }

    /// Whether `status_code` belongs to this class.
    pub fn contains(self, status_code: u16) -> bool {
        (self.lower_bound()..=self.upper_bound()).contains(&status_code)
    }
}

impl fmt::Display for HttpStatusClass {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Server-side aggregate of the request-log rows matching a filter set, grouped
/// by HTTP status class. Every count is produced by a SQL aggregate over the
/// persisted `log_request` rows — nothing is derived from a page sample.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RequestLogStatusSummary {
    /// All rows matching the filter set (`total = sum(classes) + unclassified`).
    pub total: i64,
    pub success: i64,
    pub redirection: i64,
    pub client_error: i64,
    pub server_error: i64,
    /// Rows matching the filter set whose status code is absent or outside
    /// `200..=599` (for example `1xx` responses), so class counts never
    /// silently drop rows from the total.
    pub unclassified: i64,
}

impl RequestLogStatusSummary {
    /// Count for one status class.
    pub fn count(self, status_class: HttpStatusClass) -> i64 {
        match status_class {
            HttpStatusClass::Success => self.success,
            HttpStatusClass::Redirection => self.redirection,
            HttpStatusClass::ClientError => self.client_error,
            HttpStatusClass::ServerError => self.server_error,
        }
    }

    /// All counts in ascending class order.
    pub fn ordered_counts(self) -> [(HttpStatusClass, i64); 4] {
        [
            (HttpStatusClass::Success, self.success),
            (HttpStatusClass::Redirection, self.redirection),
            (HttpStatusClass::ClientError, self.client_error),
            (HttpStatusClass::ServerError, self.server_error),
        ]
    }

    /// True when the class counts plus the unclassified remainder add up to
    /// `total`; a store that violates this would publish an inconsistent
    /// aggregate.
    pub fn is_consistent(self) -> bool {
        self.success + self.redirection + self.client_error + self.server_error + self.unclassified
            == self.total
    }
}

/// Offset-mode request log list query. Filtering, sorting, and page selection are
/// pushed to SQL (`LIMIT`/`OFFSET`) by store implementations — never collected and
/// sliced in process memory (`PAGINATION_SPEC.md` §2).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestLogListQuery {
    pub trace_id: Option<String>,
    pub request_id: Option<String>,
    /// Literal path prefix filter: matches the exact path and every nested path
    /// under it (`/v1/chat` also matches `/v1/chat/completions`).
    pub path_prefix: Option<String>,
    pub tenant_id: Option<String>,
    pub api_surface: Option<LogApiSurface>,
    /// HTTP method filter (for example `GET`).
    pub method: Option<String>,
    pub operation_id: Option<String>,
    pub service: Option<String>,
    /// Exact HTTP status code filter (`100..=599`).
    pub status_code: Option<u16>,
    /// HTTP status class bucket filter (`2xx`..`5xx`), pushed to SQL as an
    /// inclusive code range.
    pub status_class: Option<HttpStatusClass>,
    /// Inclusive lower bound on `duration_ms` (milliseconds).
    pub duration_min: Option<i64>,
    /// Inclusive upper bound on `duration_ms` (milliseconds).
    pub duration_max: Option<i64>,
    /// Inclusive lower bound on `created_at` (epoch seconds).
    pub created_from: Option<i64>,
    /// Inclusive upper bound on `created_at` (epoch seconds).
    pub created_to: Option<i64>,
    /// 1-based page number.
    pub page: i64,
    /// Rows per page, clamped to `1..=MAX_LIST_PAGE_SIZE`.
    pub page_size: i64,
}

impl Default for RequestLogListQuery {
    fn default() -> Self {
        Self::new(1, DEFAULT_LIST_PAGE_SIZE)
    }
}

impl RequestLogListQuery {
    pub fn new(page: i64, page_size: i64) -> Self {
        Self {
            trace_id: None,
            request_id: None,
            path_prefix: None,
            tenant_id: None,
            api_surface: None,
            method: None,
            operation_id: None,
            service: None,
            status_code: None,
            status_class: None,
            duration_min: None,
            duration_max: None,
            created_from: None,
            created_to: None,
            page: page.max(1),
            page_size: page_size.clamp(1, MAX_LIST_PAGE_SIZE),
        }
    }

    pub fn with_trace_id(mut self, trace_id: impl Into<String>) -> Self {
        self.trace_id = Some(trace_id.into());
        self
    }

    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.request_id = Some(request_id.into());
        self
    }

    pub fn with_path_prefix(mut self, path_prefix: impl Into<String>) -> Self {
        self.path_prefix = Some(path_prefix.into());
        self
    }

    pub fn with_tenant_id(mut self, tenant_id: impl Into<String>) -> Self {
        self.tenant_id = Some(tenant_id.into());
        self
    }

    pub fn with_method(mut self, method: impl Into<String>) -> Self {
        self.method = Some(method.into());
        self
    }

    pub fn with_api_surface(mut self, api_surface: LogApiSurface) -> Self {
        self.api_surface = Some(api_surface);
        self
    }

    pub fn with_operation_id(mut self, operation_id: impl Into<String>) -> Self {
        self.operation_id = Some(operation_id.into());
        self
    }

    pub fn with_service(mut self, service: impl Into<String>) -> Self {
        self.service = Some(service.into());
        self
    }

    pub fn with_status_code(mut self, status_code: u16) -> Self {
        self.status_code = Some(status_code);
        self
    }

    pub fn with_status_class(mut self, status_class: HttpStatusClass) -> Self {
        self.status_class = Some(status_class);
        self
    }

    pub fn with_duration_min(mut self, duration_min: i64) -> Self {
        self.duration_min = Some(duration_min);
        self
    }

    pub fn with_duration_max(mut self, duration_max: i64) -> Self {
        self.duration_max = Some(duration_max);
        self
    }

    pub fn with_created_range(mut self, from: i64, to: i64) -> Self {
        self.created_from = Some(from);
        self.created_to = Some(to);
        self
    }

    pub fn offset(&self) -> i64 {
        (self.page - 1) * self.page_size
    }
}

/// Offset-mode page result with authoritative total count.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestLogPage {
    pub items: Vec<RequestLogRow>,
    pub total: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_query_uses_spec_pagination() {
        let query = RequestLogListQuery::default();
        assert_eq!(1, query.page);
        assert_eq!(DEFAULT_LIST_PAGE_SIZE, query.page_size);
    }

    #[test]
    fn page_size_is_clamped_to_spec_bounds() {
        assert_eq!(1, RequestLogListQuery::new(0, 0).page_size);
        assert_eq!(
            MAX_LIST_PAGE_SIZE,
            RequestLogListQuery::new(1, 10_000).page_size
        );
        assert_eq!(1, RequestLogListQuery::new(0, 20).page);
    }

    #[test]
    fn offset_is_zero_based() {
        assert_eq!(0, RequestLogListQuery::new(1, 20).offset());
        assert_eq!(40, RequestLogListQuery::new(3, 20).offset());
    }

    #[test]
    fn status_class_round_trips_canonical_strings_and_bounds() {
        for status_class in HttpStatusClass::ALL {
            assert_eq!(
                Some(status_class),
                HttpStatusClass::parse(status_class.as_str())
            );
            assert!(status_class.contains(status_class.lower_bound()));
            assert!(status_class.contains(status_class.upper_bound()));
            assert!(!status_class.contains(status_class.lower_bound() - 1));
            assert!(!status_class.contains(status_class.upper_bound() + 1));
        }
        assert_eq!(None, HttpStatusClass::parse("1xx"));
        assert_eq!(None, HttpStatusClass::parse("200"));
        assert_eq!("4xx", HttpStatusClass::ClientError.to_string());
    }

    #[test]
    fn status_summary_reports_ordered_counts_and_consistency() {
        let summary = RequestLogStatusSummary {
            total: 11,
            success: 6,
            redirection: 1,
            client_error: 2,
            server_error: 1,
            unclassified: 1,
        };
        assert!(summary.is_consistent());
        assert_eq!(2, summary.count(HttpStatusClass::ClientError));
        assert_eq!(
            [
                (HttpStatusClass::Success, 6),
                (HttpStatusClass::Redirection, 1),
                (HttpStatusClass::ClientError, 2),
                (HttpStatusClass::ServerError, 1),
            ],
            summary.ordered_counts()
        );
        let inconsistent = RequestLogStatusSummary {
            unclassified: 0,
            ..summary
        };
        assert!(!inconsistent.is_consistent());
    }

    #[test]
    fn query_builder_sets_status_class_filter() {
        let query = RequestLogListQuery::default().with_status_class(HttpStatusClass::ServerError);
        assert_eq!(Some(HttpStatusClass::ServerError), query.status_class);
        assert_eq!(None, RequestLogListQuery::default().status_class);
    }
}
