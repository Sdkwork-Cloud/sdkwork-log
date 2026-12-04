//! End-to-end router contract for `requestLogs.statusSummary.retrieve`: the
//! static status-summary path must win over the `{id}` detail route, the
//! aggregate must be served from the store (never from a page sample), and
//! invalid filter values must be rejected with a numeric `ProblemDetail` code.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Extension;
use sdkwork_log_core::{
    HttpStatusClass, RequestLogDurationSummary, RequestLogListQuery, RequestLogPage,
    RequestLogRecord, RequestLogRow, RequestLogStatusSummary, RequestLogStore,
    RequestLogStoreError,
};
use sdkwork_routes_log_backend_api::build_router;
use sdkwork_web_core::{
    ServerRequestId, WebApiSurface, WebAuthLevel, WebAuthMode, WebDeploymentMode, WebEnvironment,
    WebLoginScope, WebRequestContext, WebRequestPrincipal, WebSubjectType, WebTransportFacts,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;

/// Store double that records the query it receives and returns one fixed
/// aggregate; `list` / `get_by_id` are deliberately unavailable so a request
/// that falls through to the detail route fails the test.
#[derive(Default)]
struct SummaryStore {
    received: Mutex<Option<RequestLogListQuery>>,
}

#[async_trait::async_trait]
impl RequestLogStore for SummaryStore {
    async fn save(&self, _record: RequestLogRecord) -> Result<(), RequestLogStoreError> {
        Ok(())
    }

    async fn list(
        &self,
        _query: RequestLogListQuery,
    ) -> Result<RequestLogPage, RequestLogStoreError> {
        panic!("status summary must not call list");
    }

    async fn count(
        &self,
        _query: RequestLogListQuery,
    ) -> Result<i64, RequestLogStoreError> {
        panic!("status summary must not call count");
    }

    async fn get_by_id(
        &self,
        id: &str,
    ) -> Result<Option<RequestLogRow>, RequestLogStoreError> {
        panic!("the static status-summary path must not fall through to the detail route for {id}");
    }

    async fn status_summary(
        &self,
        query: RequestLogListQuery,
    ) -> Result<RequestLogStatusSummary, RequestLogStoreError> {
        *self.received.lock().expect("received lock") = Some(query);
        Ok(RequestLogStatusSummary {
            total: 9,
            success: 4,
            redirection: 1,
            client_error: 3,
            server_error: 1,
            unclassified: 0,
            duration: RequestLogDurationSummary {
                count: 8,
                avg_duration_ms: Some(42),
                max_duration_ms: Some(1200),
                p95_duration_ms: Some(900),
            },
        })
    }
}

fn request_context() -> WebRequestContext {
    let principal = WebRequestPrincipal::builder()
        .tenant_id("100001")
        .organization_id(Some("0".to_owned()))
        .login_scope(WebLoginScope::Tenant)
        .user_id("user-test")
        .session_id(Some("session-test".to_owned()))
        .app_id("log-console")
        .environment(WebEnvironment::Prod)
        .deployment_mode(WebDeploymentMode::Saas)
        .auth_level(WebAuthLevel::Password)
        .subject_type(WebSubjectType::User)
        .permission_scope(vec!["log.tenant.read".to_owned()])
        .build();
    WebRequestContext {
        request_id: ServerRequestId("req-test".to_owned()),
        api_surface: WebApiSurface::BackendApi,
        auth_mode: WebAuthMode::DualToken,
        principal: Some(principal),
        transport: WebTransportFacts {
            path: "/backend/v3/api/log/request_logs/status_summary".to_owned(),
            method: "GET".to_owned(),
            auth_token_present: true,
            access_token_present: true,
            api_key_present: false,
            ingress_token_present: false,
            oauth_bearer_present: false,
            agent_token_present: false,
        },
        locale: None,
        client_kind: None,
        operation: None,
        trace_id: None,
        idempotency_key: None,
    }
}

async fn get(store: Arc<SummaryStore>, uri: &str) -> axum::response::Response {
    let store: Arc<dyn RequestLogStore> = store;
    let app = build_router(store).layer(Extension(request_context()));
    app.oneshot(
        Request::builder()
            .method("GET")
            .uri(uri)
            .body(Body::empty())
            .expect("request"),
    )
    .await
    .expect("router response")
}

async fn body_json(response: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    serde_json::from_slice(&bytes).expect("json body")
}

#[tokio::test]
async fn status_summary_route_serves_store_aggregate_not_the_detail_route() {
    let store = Arc::new(SummaryStore::default());
    let response = tokio::time::timeout(
        Duration::from_secs(10),
        get(
            store.clone(),
            "/backend/v3/api/log/request_logs/status_summary?status_class=4xx&page=3&page_size=5",
        ),
    )
    .await
    .expect("timeout");
    assert_eq!(StatusCode::OK, response.status());
    let json = body_json(response).await;

    assert_eq!(0, json["code"].as_i64().expect("numeric success code"));
    assert!(json["traceId"].as_str().is_some_and(|value| !value.is_empty()));
    let item = &json["data"]["item"];
    assert_eq!("9", item["total"].as_str().expect("total int64 string"));
    assert_eq!("0", item["unclassified"].as_str().expect("unclassified"));
    let classes = item["statusClasses"].as_array().expect("statusClasses");
    let observed = classes
        .iter()
        .map(|entry| {
            (
                entry["statusClass"].as_str().expect("class"),
                entry["count"].as_str().expect("count"),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        vec![("2xx", "4"), ("3xx", "1"), ("4xx", "3"), ("5xx", "1")],
        observed
    );

    let duration = &item["duration"];
    assert_eq!("8", duration["count"].as_str().expect("duration sample count"));
    assert_eq!("42", duration["avgDurationMs"].as_str().expect("average duration"));
    assert_eq!("1200", duration["maxDurationMs"].as_str().expect("maximum duration"));
    assert_eq!("900", duration["p95DurationMs"].as_str().expect("p95 duration"));

    let received = store
        .received
        .lock()
        .expect("received lock")
        .clone()
        .expect("store query");
    assert_eq!(Some(HttpStatusClass::ClientError), received.status_class);
    assert_eq!(Some("100001"), received.tenant_id.as_deref());
    // Pagination fields never reach the aggregate: the handler asks for the complete filter set.
    assert_eq!(1, received.page);
    assert_eq!(20, received.page_size);
}

#[tokio::test]
async fn status_summary_route_rejects_an_unknown_status_class() {
    let store = Arc::new(SummaryStore::default());
    let response = tokio::time::timeout(
        Duration::from_secs(10),
        get(store, "/backend/v3/api/log/request_logs/status_summary?status_class=6xx"),
    )
    .await
    .expect("timeout");
    assert_eq!(StatusCode::BAD_REQUEST, response.status());
    let json = body_json(response).await;
    assert_eq!(
        40001,
        json["code"].as_i64().expect("numeric problem code"),
        "invalid filter value maps to the platform bad-request problem code"
    );
    assert!(json["traceId"].as_str().is_some_and(|value| !value.is_empty()));
}
