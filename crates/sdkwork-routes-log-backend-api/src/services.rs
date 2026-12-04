//! Query service over the framework-agnostic [`RequestLogStore`].

use crate::response::ApiProblem;
use sdkwork_log_core::{
    RequestLogListQuery, RequestLogPage, RequestLogRow, RequestLogStatusSummary, RequestLogStore,
};
use std::sync::Arc;

#[derive(Clone)]
pub struct LogQueryService {
    store: Arc<dyn RequestLogStore>,
}

impl LogQueryService {
    pub fn new(store: Arc<dyn RequestLogStore>) -> Self {
        Self { store }
    }

    /// Lists one page of request logs.
    ///
    /// The wire contract still carries `total` for the page-number paginator,
    /// and the store fills it in that mode. A keyset read (console "next page")
    /// answers from `has_more` + `next_cursor` and returns `total: 0`, so it
    /// never pays an exact aggregate over the whole filtered set — that count
    /// visits every row and was measured in the hundreds of milliseconds on a
    /// multi-million-row table, while the page itself is a sub-millisecond
    /// index seek.
    pub async fn list_request_logs(
        &self,
        query: RequestLogListQuery,
    ) -> Result<RequestLogPage, ApiProblem> {
        self.store.list(query).await.map_err(|error| {
            ApiProblem::dependency_unavailable(format!(
                "request log store error: {}",
                error.message
            ))
        })
    }

    /// Fetches one row by id with the full redacted bodies.
    pub async fn get_request_log(
        &self,
        id: &str,
    ) -> Result<Option<RequestLogRow>, ApiProblem> {
        self.store.get_by_id(id).await.map_err(|error| {
            ApiProblem::dependency_unavailable(format!(
                "request log store error: {}",
                error.message
            ))
        })
    }

    /// Server-side status-class aggregate over the same filters as the list.
    pub async fn status_summary(
        &self,
        query: RequestLogListQuery,
    ) -> Result<RequestLogStatusSummary, ApiProblem> {
        self.store.status_summary(query).await.map_err(|error| {
            ApiProblem::dependency_unavailable(format!(
                "request log store error: {}",
                error.message
            ))
        })
    }
}
