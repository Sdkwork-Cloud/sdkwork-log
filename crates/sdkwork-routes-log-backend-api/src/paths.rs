//! Route paths for the log backend-api.

pub mod request_logs {
    /// Request log list/search (offset pagination, traceId filters).
    pub const PATH: &str = "/backend/v3/api/log/request_logs";
}

pub mod request_log_detail {
    /// Request log detail by row id (full redacted request/response bodies).
    pub const PATH: &str = "/backend/v3/api/log/request_logs/{id}";
}

pub mod request_log_status_summary {
    /// Server-side HTTP status-class aggregate over the request-log filters.
    /// Registered as a static path so it can never be shadowed by the
    /// `{id}` detail route.
    pub const PATH: &str = "/backend/v3/api/log/request_logs/status_summary";
}
