//! Integration tests for the SQLx request log store (SQLite in-memory).

use sdkwork_log_core::{
    HttpStatusClass, LogApiSurface, RequestLogListQuery, RequestLogRecord, RequestLogStore,
};
use sdkwork_log_store_sqlx::SqlxRequestLogStore;
use sqlx::sqlite::SqlitePoolOptions;

async fn test_pool() -> sqlx::SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("sqlite memory pool");
    sqlx::migrate!("./migrations").run(&pool).await.expect("migrate");
    pool
}

fn record(trace_id: &str, request_id: &str, status: u16) -> RequestLogRecord {
    RequestLogRecord {
        trace_id: trace_id.to_owned(),
        request_id: request_id.to_owned(),
        tenant_id: Some("100001".to_owned()),
        user_id: Some("user-1".to_owned()),
        user_name: Some("测试管理员".to_owned()),
        api_surface: LogApiSurface::BackendApi,
        path: "/backend/v3/api/log/request_logs".to_owned(),
        retention: None,
        method: "GET".to_owned(),
        operation_id: Some("log.requestLogs.list".to_owned()),
        service: Some("sdkwork-api-log-assembly".to_owned()),
        environment: Some("prod".to_owned()),
        auth_mode: Some("dual-token".to_owned()),
        status_code: Some(status),
        duration_ms: Some(12),
        error_code: None,
        failed_stage: None,
        query_params: Some("page=1&page_size=20&token=[REDACTED]".to_owned()),
        request_headers: Some("{\"user-agent\":\"test-agent\"}".to_owned()),
        client_ip_hash: Some("a".repeat(64)),
        client_ip_masked: Some("203.0.113.x".to_owned()),
        request_body: Some("{\"prompt\":\"hi\",\"secret\":\"[REDACTED]\"}".to_owned()),
        response_body: Some("{\"choices\":[]}".to_owned()),
    }
}

#[tokio::test]
async fn save_then_list_round_trip() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    store.save(record("trace-a", "req-a", 200)).await.expect("save");

    let page = store
        .list(RequestLogListQuery::default())
        .await
        .expect("list");
    assert_eq!(1, page.total);
    assert_eq!(1, page.items.len());
    let row = &page.items[0];
    assert_eq!("trace-a", row.record.trace_id);
    assert_eq!("req-a", row.record.request_id);
    assert_eq!(Some(200), row.record.status_code);
    assert_eq!(LogApiSurface::BackendApi, row.record.api_surface);
    assert!(!row.id.is_empty());
    assert!(row.expires_at.unwrap_or(0) > row.created_at);
    // OBSERVABILITY_SPEC §2 SHOULD fields survive the round trip.
    assert_eq!(Some("sdkwork-api-log-assembly".to_owned()), row.record.service);
    assert_eq!(Some("prod".to_owned()), row.record.environment);
    assert_eq!(Some("dual-token".to_owned()), row.record.auth_mode);
    assert_eq!(
        Some("page=1&page_size=20&token=[REDACTED]".to_owned()),
        row.record.query_params
    );
    assert_eq!(
        Some("{\"user-agent\":\"test-agent\"}".to_owned()),
        row.record.request_headers
    );
    // Identity capture columns survive the round trip.
    assert_eq!(Some("测试管理员".to_owned()), row.record.user_name);
    assert_eq!(Some("203.0.113.x".to_owned()), row.record.client_ip_masked);
    assert_eq!(Some("a".repeat(64)), row.record.client_ip_hash);
}

#[tokio::test]
async fn list_is_newest_first() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    store.save(record("trace-1", "req-1", 200)).await.expect("save");
    store.save(record("trace-2", "req-2", 404)).await.expect("save");

    let page = store
        .list(RequestLogListQuery::default())
        .await
        .expect("list");
    assert_eq!(2, page.items.len());
    // Same-second rows tie-break by uuid v7 id (time-ordered DESC).
    assert_eq!("req-2", page.items[0].record.request_id);
}

#[tokio::test]
async fn list_filters_by_trace_id_and_status() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    store.save(record("trace-1", "req-1", 200)).await.expect("save");
    store.save(record("trace-2", "req-2", 200)).await.expect("save");
    store.save(record("trace-3", "req-3", 500)).await.expect("save");

    let by_trace = store
        .list(
            RequestLogListQuery::default().with_trace_id("trace-2"),
        )
        .await
        .expect("list");
    assert_eq!(1, by_trace.total);
    assert_eq!("trace-2", by_trace.items[0].record.trace_id);

    let by_status = store
        .list(RequestLogListQuery::default().with_status_code(200))
        .await
        .expect("list");
    assert_eq!(2, by_status.total);
}

#[tokio::test]
async fn list_filters_by_status_class() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    for (trace, status) in [
        ("trace-200", 200),
        ("trace-204", 204),
        ("trace-302", 302),
        ("trace-404", 404),
        ("trace-500", 500),
        ("trace-503", 503),
    ] {
        store
            .save(record(trace, trace, status))
            .await
            .expect("save");
    }

    for (status_class, expected) in [
        (HttpStatusClass::Success, 2),
        (HttpStatusClass::Redirection, 1),
        (HttpStatusClass::ClientError, 1),
        (HttpStatusClass::ServerError, 2),
    ] {
        let page = store
            .list(RequestLogListQuery::default().with_status_class(status_class))
            .await
            .expect("list");
        assert_eq!(expected, page.total, "{status_class} total");
        assert_eq!(
            expected as usize,
            page.items.len(),
            "{status_class} page rows"
        );
        for row in &page.items {
            let status = row.record.status_code.expect("status code");
            assert!(status_class.contains(status), "{status} is not {status_class}");
        }
    }

    let all = store.list(RequestLogListQuery::default()).await.expect("list");
    assert_eq!(6, all.total);
}

#[tokio::test]
async fn status_summary_aggregates_the_whole_filtered_set() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    for (trace, status) in [
        ("trace-200", 200),
        ("trace-201", 201),
        ("trace-302", 302),
        ("trace-404", 404),
        ("trace-500", 500),
    ] {
        store
            .save(record(trace, trace, status))
            .await
            .expect("save");
    }
    // A row without a status code and a 1xx row are honest "unclassified"
    // members: they count toward the total but not toward any class.
    let mut missing_status = record("trace-none", "trace-none", 200);
    missing_status.status_code = None;
    store.save(missing_status).await.expect("save unclassified");
    store
        .save(record("trace-101", "trace-101", 101))
        .await
        .expect("save 1xx");

    let summary = store
        .status_summary(RequestLogListQuery::default())
        .await
        .expect("summary");
    assert_eq!(7, summary.total);
    assert_eq!(2, summary.success);
    assert_eq!(1, summary.redirection);
    assert_eq!(1, summary.client_error);
    assert_eq!(1, summary.server_error);
    assert_eq!(2, summary.unclassified);
    assert!(summary.is_consistent());
    // Every seeded row records the same 12 ms duration.
    assert_eq!(7, summary.duration.count);
    assert_eq!(Some(12), summary.duration.avg_duration_ms);
    assert_eq!(Some(12), summary.duration.max_duration_ms);
    assert_eq!(Some(12), summary.duration.p95_duration_ms);
    assert!(summary.duration.is_consistent());

    // Pagination fields never narrow the aggregate.
    let paginated = store
        .status_summary(RequestLogListQuery::new(3, 1))
        .await
        .expect("summary");
    assert_eq!(summary, paginated);

    // The same filters as the list narrow the aggregate too.
    let scoped = store
        .status_summary(RequestLogListQuery::default().with_status_class(HttpStatusClass::ServerError))
        .await
        .expect("summary");
    assert_eq!(1, scoped.total);
    assert_eq!(1, scoped.server_error);
    assert_eq!(1, scoped.duration.count);
    assert!(scoped.is_consistent());
    assert!(scoped.duration.is_consistent());

    let by_request = store
        .status_summary(RequestLogListQuery::default().with_request_id("trace-404"))
        .await
        .expect("summary");
    assert_eq!(1, by_request.total);
    assert_eq!(1, by_request.client_error);
    assert_eq!(1, by_request.duration.count);
    assert!(by_request.is_consistent());
}

#[tokio::test]
async fn status_summary_duration_metrics_cover_the_whole_filtered_set() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    // 20 rows with durations 1..=20 and one row without any recorded duration.
    for duration in 1..=20 {
        let mut row = record(&format!("trace-{duration}"), &format!("req-{duration}"), 200);
        row.duration_ms = Some(duration);
        store.save(row).await.expect("save");
    }
    let mut untimed = record("trace-untimed", "req-untimed", 200);
    untimed.duration_ms = None;
    store.save(untimed).await.expect("save untimed");

    let summary = store
        .status_summary(RequestLogListQuery::default())
        .await
        .expect("summary");
    assert_eq!(21, summary.total, "the untimed row still counts in the total");
    // Only the 20 rows that recorded a duration are sampled.
    assert_eq!(20, summary.duration.count);
    // sum(1..=20) = 210; 210 / 20 = 10.5 rounds to 11.
    assert_eq!(Some(11), summary.duration.avg_duration_ms);
    assert_eq!(Some(20), summary.duration.max_duration_ms);
    // Nearest-rank p95 of 20 samples is the 19th value.
    assert_eq!(Some(19), summary.duration.p95_duration_ms);
    assert!(summary.duration.is_consistent());
}

#[tokio::test]
async fn status_summary_duration_metrics_are_absent_when_no_duration_was_recorded() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    let mut untimed = record("trace-untimed", "req-untimed", 200);
    untimed.duration_ms = None;
    store.save(untimed).await.expect("save untimed");

    let summary = store
        .status_summary(RequestLogListQuery::default())
        .await
        .expect("summary");
    assert_eq!(1, summary.total);
    assert_eq!(
        sdkwork_log_core::RequestLogDurationSummary::default(),
        summary.duration,
        "no recorded duration means no average and no fabricated zero"
    );
    assert!(summary.duration.is_consistent());
}

#[tokio::test]
async fn status_summary_duration_metrics_respect_the_duration_filters() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    for (trace, duration) in [("trace-fast", 40), ("trace-mid", 500), ("trace-slow", 900)] {
        let mut row = record(trace, trace, 200);
        row.duration_ms = Some(duration);
        store.save(row).await.expect("save");
    }

    let bounded = store
        .status_summary(
            RequestLogListQuery::default()
                .with_duration_min(100)
                .with_duration_max(1000),
        )
        .await
        .expect("summary");
    assert_eq!(2, bounded.total);
    assert_eq!(2, bounded.duration.count);
    assert_eq!(Some(700), bounded.duration.avg_duration_ms);
    assert_eq!(Some(900), bounded.duration.max_duration_ms);
    assert!(bounded.duration.is_consistent());
}

#[tokio::test]
async fn status_summary_is_zero_when_nothing_matches() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    let summary = store
        .status_summary(RequestLogListQuery::default())
        .await
        .expect("summary");
    assert_eq!(
        sdkwork_log_core::RequestLogStatusSummary::default(),
        summary
    );
}

#[tokio::test]
async fn list_filters_by_path_prefix_and_matches_literally() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    let mut chat = record("trace-1", "req-1", 200);
    chat.path = "/v1/chat/completions".to_owned();
    store.save(chat).await.expect("save chat");
    let mut nested = record("trace-2", "req-2", 200);
    nested.path = "/v1/chat/completions/stream".to_owned();
    store.save(nested).await.expect("save nested");
    let mut embeddings = record("trace-3", "req-3", 200);
    embeddings.path = "/v1/embeddings".to_owned();
    store.save(embeddings).await.expect("save embeddings");

    let nested_prefix = store
        .list(RequestLogListQuery::default().with_path_prefix("/v1/chat"))
        .await
        .expect("list");
    assert_eq!(2, nested_prefix.total);

    let exact = store
        .list(RequestLogListQuery::default().with_path_prefix("/v1/embeddings"))
        .await
        .expect("list");
    assert_eq!(1, exact.total);
    assert_eq!("req-3", exact.items[0].record.request_id);

    // `%` and `_` in the input are literal, not LIKE wildcards.
    let wildcard = store
        .list(RequestLogListQuery::default().with_path_prefix("/v1/ch%t"))
        .await
        .expect("list");
    assert_eq!(0, wildcard.total);
}

#[tokio::test]
async fn list_pushes_pagination_to_sql() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    for index in 0..5 {
        store
            .save(record(&format!("trace-{index}"), &format!("req-{index}"), 200))
            .await
            .expect("save");
    }

    let first = store
        .list(RequestLogListQuery::new(1, 2))
        .await
        .expect("list");
    assert_eq!(5, first.total);
    assert_eq!(2, first.items.len());

    let last = store
        .list(RequestLogListQuery::new(3, 2))
        .await
        .expect("list");
    assert_eq!(1, last.items.len());
    assert_eq!("req-0", last.items[0].record.request_id);
}

#[tokio::test]
async fn list_scopes_by_tenant() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    let mut other = record("trace-1", "req-1", 200);
    other.tenant_id = Some("100002".to_owned());
    store.save(record("trace-1", "req-0", 200)).await.expect("save");
    store.save(other).await.expect("save");

    let page = store
        .list(RequestLogListQuery::default().with_tenant_id("100001"))
        .await
        .expect("list");
    assert_eq!(1, page.total);
    assert_eq!("100001", page.items[0].record.tenant_id.as_deref().unwrap());
}

#[tokio::test]
async fn list_filters_by_service() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    let mut other = record("trace-1", "req-1", 200);
    other.service = Some("sdkwork-api-iam-assembly".to_owned());
    store.save(record("trace-1", "req-0", 200)).await.expect("save");
    store.save(other).await.expect("save");

    let page = store
        .list(RequestLogListQuery::default().with_service("sdkwork-api-iam-assembly"))
        .await
        .expect("list");
    assert_eq!(1, page.total);
    assert_eq!(
        "sdkwork-api-iam-assembly",
        page.items[0].record.service.as_deref().unwrap()
    );
}

#[tokio::test]
async fn list_filters_by_method() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    let mut post = record("trace-1", "req-0", 200);
    post.method = "POST".to_owned();
    store.save(post).await.expect("save post");
    let mut put = record("trace-2", "req-1", 200);
    put.method = "PUT".to_owned();
    store.save(put).await.expect("save put");
    store.save(record("trace-3", "req-2", 200)).await.expect("save get");

    let page = store
        .list(RequestLogListQuery::default().with_method("PUT"))
        .await
        .expect("list");
    assert_eq!(1, page.total);
    assert_eq!("PUT", page.items[0].record.method);
    assert_eq!("req-1", page.items[0].record.request_id);

    let all = store.list(RequestLogListQuery::default()).await.expect("list");
    assert_eq!(3, all.total);
}

#[tokio::test]
async fn list_filters_by_duration_range() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    let mut slow = record("trace-1", "req-1", 200);
    slow.duration_ms = Some(2500);
    store.save(slow).await.expect("save slow");
    let mut fast = record("trace-2", "req-2", 200);
    fast.duration_ms = Some(120);
    store.save(fast).await.expect("save fast");
    let mut medium = record("trace-3", "req-3", 200);
    medium.duration_ms = Some(750);
    store.save(medium).await.expect("save medium");

    let bounded = store
        .list(
            RequestLogListQuery::default()
                .with_duration_min(500)
                .with_duration_max(1000),
        )
        .await
        .expect("list");
    assert_eq!(1, bounded.total);
    assert_eq!("trace-3", bounded.items[0].record.trace_id);

    let open_upper = store
        .list(RequestLogListQuery::default().with_duration_max(100))
        .await
        .expect("list");
    assert_eq!(0, open_upper.total);

    let open_lower = store
        .list(RequestLogListQuery::default().with_duration_min(1000))
        .await
        .expect("list");
    assert_eq!(1, open_lower.total);
    assert_eq!("trace-1", open_lower.items[0].record.trace_id);

    let all = store.list(RequestLogListQuery::default()).await.expect("list");
    assert_eq!(3, all.total);
}

#[tokio::test]
async fn save_assigns_expires_at_from_retention() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    let now = sdkwork_log_store_sqlx::now_epoch_secs();

    let mut permanent = record("trace-perm", "req-perm", 200);
    permanent.retention = Some(sdkwork_log_core::LogRetention::Permanent);
    store.save(permanent).await.expect("save permanent");

    let mut monthly = record("trace-month", "req-month", 200);
    monthly.retention = Some(sdkwork_log_core::LogRetention::Days(30));
    store.save(monthly).await.expect("save monthly");

    let mut declared = record("trace-declared", "req-declared", 200);
    declared.retention = Some(sdkwork_log_core::LogRetention::Days(7));
    store.save(declared).await.expect("save declared");

    let page = store.list(RequestLogListQuery::default()).await.expect("list");
    assert_eq!(3, page.total);
    let rows = &page.items;
    let permanent_row = rows
        .iter()
        .find(|row| row.record.trace_id == "trace-perm")
        .expect("permanent row");
    assert_eq!(None, permanent_row.expires_at, "permanent rows never expire");
    let monthly_row = rows
        .iter()
        .find(|row| row.record.trace_id == "trace-month")
        .expect("monthly row");
    assert!(monthly_row.expires_at.unwrap() >= now + 30 * 86_400);
    let declared_row = rows
        .iter()
        .find(|row| row.record.trace_id == "trace-declared")
        .expect("declared row");
    assert!(declared_row.expires_at.unwrap() >= now + 7 * 86_400);
}

#[tokio::test]
async fn save_without_retention_uses_store_ttl() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    let now = sdkwork_log_store_sqlx::now_epoch_secs();
    store.save(record("trace-ttl", "req-ttl", 200)).await.expect("save");

    let page = store.list(RequestLogListQuery::default()).await.expect("list");
    assert_eq!(1, page.total);
    // Undeclared rows fall back to the store default TTL (1 month).
    assert!(page.items[0].expires_at.unwrap() >= now + 30 * 86_400);
}

#[tokio::test]
async fn error_code_and_ranges_are_stored() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    let mut failed = record("trace-err", "req-err", 401);
    failed.error_code = Some(40101);
    store.save(failed).await.expect("save");

    let now = sdkwork_log_store_sqlx::now_epoch_secs();
    let page = store
        .list(
            RequestLogListQuery::default()
                .with_created_range(now - 60, now + 60)
                .with_request_id("req-err"),
        )
        .await
        .expect("list");
    assert_eq!(1, page.total);
    assert_eq!(Some(40101), page.items[0].record.error_code);
    assert_eq!(Some(401), page.items[0].record.status_code);
}

#[tokio::test]
async fn get_by_id_round_trips_full_input_and_output_bodies() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    let mut saved = record("trace-body", "req-body", 200);
    saved.request_body = Some("{\"prompt\":\"hi\",\"secret\":\"[REDACTED]\"}".to_owned());
    saved.response_body = Some("{\"choices\":[{\"text\":\"ok\"}]}".to_owned());
    store.save(saved).await.expect("save");

    let listed = store
        .list(RequestLogListQuery::default().with_request_id("req-body"))
        .await
        .expect("list");
    let id = listed.items[0].id.clone();

    // List rows intentionally omit the potentially large bodies.
    assert_eq!(None, listed.items[0].record.request_body);
    assert_eq!(None, listed.items[0].record.response_body);

    let fetched = store
        .get_by_id(&id)
        .await
        .expect("get")
        .expect("row exists");
    assert_eq!(id, fetched.id);
    assert_eq!(
        Some("{\"prompt\":\"hi\",\"secret\":\"[REDACTED]\"}".to_owned()),
        fetched.record.request_body
    );
    assert_eq!(
        Some("{\"choices\":[{\"text\":\"ok\"}]}".to_owned()),
        fetched.record.response_body
    );
    assert_eq!("trace-body", fetched.record.trace_id);
}

#[tokio::test]
async fn get_by_id_returns_none_for_unknown_id() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    store.save(record("trace-1", "req-1", 200)).await.expect("save");
    assert_eq!(None, store.get_by_id("does-not-exist").await.expect("get"));
}

#[tokio::test]
async fn save_allows_missing_bodies() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    let mut saved = record("trace-none", "req-none", 204);
    saved.request_body = None;
    saved.response_body = None;
    store.save(saved).await.expect("save");

    let listed = store
        .list(RequestLogListQuery::default().with_request_id("req-none"))
        .await
        .expect("list");
    let fetched = store
        .get_by_id(&listed.items[0].id)
        .await
        .expect("get")
        .expect("row exists");
    assert_eq!(None, fetched.record.request_body);
    assert_eq!(None, fetched.record.response_body);
}

/// Keyset paging must reproduce page-number paging exactly: same rows, same
/// order, no gap and no repeat, and it must not pay for an exact total.
#[tokio::test]
async fn keyset_paging_matches_offset_paging_without_a_total_count() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    for index in 0..7 {
        store
            .save(record(&format!("trace-{index}"), &format!("req-{index}"), 200))
            .await
            .expect("save");
    }

    // Page-number mode: 7 rows in pages of 3.
    let mut offset_ids = Vec::new();
    for page in 1..=3 {
        let listed = store
            .list(RequestLogListQuery::new(page, 3))
            .await
            .expect("offset page");
        assert_eq!(7, listed.total, "page-number mode reports the exact total");
        offset_ids.extend(listed.items.into_iter().map(|row| row.record.request_id));
    }

    // Keyset mode: walk the same rows three at a time using `next_cursor`.
    let mut keyset_ids = Vec::new();
    let mut cursor = None;
    loop {
        let base = RequestLogListQuery::new(1, 3).into_keyset();
        let listed = store
            .list(match cursor.clone() {
                Some(next) => base.with_cursor(next),
                None => base,
            })
            .await
            .expect("keyset page");
        assert_eq!(0, listed.total, "a keyset read must not pay for a total");
        let reached_end = !listed.has_more;
        keyset_ids.extend(listed.items.into_iter().map(|row| row.record.request_id));
        match listed.next_cursor {
            Some(next) if !reached_end => cursor = Some(next),
            _ => break,
        }
    }

    assert_eq!(offset_ids, keyset_ids, "keyset must reproduce the offset order");
    assert_eq!(
        7,
        keyset_ids.len(),
        "keyset paging must not drop or repeat rows"
    );
    let unique: std::collections::HashSet<_> = keyset_ids.iter().collect();
    assert_eq!(7, unique.len(), "keyset pages must not repeat a row");
}

/// The cursor must be forwarded to SQL as a strict `(created_at, id)`
/// comparison so the seek stays on the index instead of degrading to a filter.
#[tokio::test]
async fn keyset_cursor_filters_strictly_by_the_seek_tuple() {
    let store = SqlxRequestLogStore::new_sqlite(test_pool().await);
    for index in 0..4 {
        store
            .save(record(&format!("trace-{index}"), &format!("req-{index}"), 200))
            .await
            .expect("save");
    }

    let first = store
        .list(RequestLogListQuery::new(1, 2))
        .await
        .expect("first page");
    let resume = first
        .next_cursor
        .clone()
        .expect("a first page of 2 of 4 rows has a cursor");

    let second = store
        .list(RequestLogListQuery::new(1, 2).into_keyset().with_cursor(resume))
        .await
        .expect("second page");

    let first_ids: Vec<_> = first
        .items
        .iter()
        .map(|row| row.record.request_id.clone())
        .collect();
    for row in &second.items {
        assert!(
            !first_ids.contains(&row.record.request_id),
            "the cursor page must not repeat a row from the previous page"
        );
    }
    assert_eq!(2, second.items.len());
    assert!(!second.has_more, "4 rows in pages of 2 ends on the second page");
}
