//! SQLx `RequestLogStore` implementation (`log_request` table, SQLite + PostgreSQL).

use crate::pool::LogStorePool;
use crate::purge::ThrottledPurge;
use crate::now_epoch_secs;
use async_trait::async_trait;
use sdkwork_log_core::{
    new_request_log_id, LogApiSurface, LogRetention, RequestLogCursor, RequestLogDurationSummary,
    RequestLogListQuery, RequestLogPage, RequestLogRecord, RequestLogRow, RequestLogStatusSummary,
    RequestLogStore, RequestLogStoreError,
};
use std::sync::Arc;

/// Default TTL for request log rows without a route retention declaration
/// (1 month). Routes may override via the web-framework `log_retention`
/// annotation, and `Permanent` rows never expire.
pub const DEFAULT_LOG_TTL_SECS: i64 = 30 * 24 * 60 * 60;

/// SQLx-backed request log store supporting SQLite and PostgreSQL.
pub struct SqlxRequestLogStore {
    pool: LogStorePool,
    ttl_secs: i64,
    purge: Arc<ThrottledPurge>,
}

impl SqlxRequestLogStore {
    /// Default TTL store for the given pool.
    pub fn new(pool: LogStorePool) -> Self {
        Self::with_ttl(pool, DEFAULT_LOG_TTL_SECS)
    }

    /// Store with an explicit TTL (epoch seconds) for `expires_at`.
    pub fn with_ttl(pool: LogStorePool, ttl_secs: i64) -> Self {
        Self {
            pool: pool.clone(),
            ttl_secs: ttl_secs.max(1),
            purge: Arc::new(ThrottledPurge::request_log(pool)),
        }
    }

    #[cfg(feature = "sqlite")]
    pub fn new_sqlite(pool: sqlx::SqlitePool) -> Self {
        Self::new(LogStorePool::Sqlite(pool))
    }

    #[cfg(feature = "postgres")]
    pub fn new_postgres(pool: sqlx::PgPool) -> Self {
        Self::new(LogStorePool::Postgres(pool))
    }
}

#[async_trait]
impl RequestLogStore for SqlxRequestLogStore {
    async fn save(&self, record: RequestLogRecord) -> Result<(), RequestLogStoreError> {
        // Throttled purge fails silently (best-effort).
        let _ = self.purge.maybe_run().await;
        let now = now_epoch_secs();
        // Route-declared retention wins; `Permanent` rows are stored with a
        // NULL `expires_at` (purge skips them). Undeclared rows use the store
        // default TTL.
        let expires_at = match record.retention {
            Some(LogRetention::Permanent) => None,
            Some(LogRetention::Days(days)) => Some(now.saturating_add(days.saturating_mul(86_400))),
            None => Some(now + self.ttl_secs),
        };
        let id = new_request_log_id();
        let api_surface = record.api_surface.as_str();

        match &self.pool {
            #[cfg(feature = "sqlite")]
            LogStorePool::Sqlite(pool) => {
                sqlx::query(
                    "INSERT INTO log_request \
                     (id, trace_id, request_id, tenant_id, user_id, user_name, api_surface, path, \
                      method, operation_id, service, environment, auth_mode, status_code, \
                      duration_ms, error_code, failed_stage, query_params, request_headers, \
                      client_ip_hash, client_ip_masked, request_body, response_body, created_at, \
                      expires_at) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(&id)
                .bind(&record.trace_id)
                .bind(&record.request_id)
                .bind(&record.tenant_id)
                .bind(&record.user_id)
                .bind(&record.user_name)
                .bind(api_surface)
                .bind(&record.path)
                .bind(&record.method)
                .bind(&record.operation_id)
                .bind(&record.service)
                .bind(&record.environment)
                .bind(&record.auth_mode)
                .bind(record.status_code.map(i32::from))
                .bind(record.duration_ms.map(|value| value as i32))
                .bind(record.error_code)
                .bind(&record.failed_stage)
                .bind(&record.query_params)
                .bind(&record.request_headers)
                .bind(&record.client_ip_hash)
                .bind(&record.client_ip_masked)
                .bind(&record.request_body)
                .bind(&record.response_body)
                .bind(now)
                .bind(expires_at)
                .execute(pool)
                .await
                .map_err(|error| {
                    RequestLogStoreError::dependency(format!("sqlite request log store: {error}"))
                })?;
            }
            #[cfg(feature = "postgres")]
            LogStorePool::Postgres(pool) => {
                sqlx::query(
                    "INSERT INTO log_request \
                     (id, trace_id, request_id, tenant_id, user_id, user_name, api_surface, path, \
                      method, operation_id, service, environment, auth_mode, status_code, \
                      duration_ms, error_code, failed_stage, query_params, request_headers, \
                      client_ip_hash, client_ip_masked, request_body, response_body, created_at, \
                      expires_at) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, \
                             $15, $16, $17, $18, $19, $20, $21, $22, $23, $24, $25)",
                )
                .bind(&id)
                .bind(&record.trace_id)
                .bind(&record.request_id)
                .bind(&record.tenant_id)
                .bind(&record.user_id)
                .bind(&record.user_name)
                .bind(api_surface)
                .bind(&record.path)
                .bind(&record.method)
                .bind(&record.operation_id)
                .bind(&record.service)
                .bind(&record.environment)
                .bind(&record.auth_mode)
                .bind(record.status_code.map(i32::from))
                .bind(record.duration_ms.map(|value| value as i32))
                .bind(record.error_code)
                .bind(&record.failed_stage)
                .bind(&record.query_params)
                .bind(&record.request_headers)
                .bind(&record.client_ip_hash)
                .bind(&record.client_ip_masked)
                .bind(&record.request_body)
                .bind(&record.response_body)
                .bind(now)
                .bind(expires_at)
                .execute(pool)
                .await
                .map_err(|error| {
                    RequestLogStoreError::dependency(format!(
                        "postgres request log store: {error}"
                    ))
                })?;
            }
        }
        Ok(())
    }

    async fn list(&self, query: RequestLogListQuery) -> Result<RequestLogPage, RequestLogStoreError> {
        match &self.pool {
            #[cfg(feature = "sqlite")]
            LogStorePool::Sqlite(pool) => list_sqlite(pool, &query).await,
            #[cfg(feature = "postgres")]
            LogStorePool::Postgres(pool) => list_postgres(pool, &query).await,
        }
    }

    async fn count(&self, query: RequestLogListQuery) -> Result<i64, RequestLogStoreError> {
        match &self.pool {
            #[cfg(feature = "sqlite")]
            LogStorePool::Sqlite(pool) => {
                let mut statement =
                    sqlx::QueryBuilder::<sqlx::Sqlite>::new("SELECT COUNT(*) FROM log_request WHERE 1=1");
                push_filters_sqlite(&mut statement, &query);
                statement
                    .build_query_scalar()
                    .fetch_one(pool)
                    .await
                    .map_err(|error| {
                        RequestLogStoreError::dependency(format!("sqlite request log count: {error}"))
                    })
            }
            #[cfg(feature = "postgres")]
            LogStorePool::Postgres(pool) => {
                let mut statement = sqlx::QueryBuilder::<sqlx::Postgres>::new(
                    "SELECT COUNT(*) FROM log_request WHERE 1=1",
                );
                push_filters_postgres(&mut statement, &query);
                statement
                    .build_query_scalar()
                    .fetch_one(pool)
                    .await
                    .map_err(|error| {
                        RequestLogStoreError::dependency(format!(
                            "postgres request log count: {error}"
                        ))
                    })
            }
        }
    }

    async fn status_summary(
        &self,
        query: RequestLogListQuery,
    ) -> Result<RequestLogStatusSummary, RequestLogStoreError> {
        match &self.pool {
            #[cfg(feature = "sqlite")]
            LogStorePool::Sqlite(pool) => summarize_sqlite(pool, &query).await,
            #[cfg(feature = "postgres")]
            LogStorePool::Postgres(pool) => summarize_postgres(pool, &query).await,
        }
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<RequestLogRow>, RequestLogStoreError> {
        match &self.pool {
            #[cfg(feature = "sqlite")]
            LogStorePool::Sqlite(pool) => {
                let mut select = sqlx::QueryBuilder::<sqlx::Sqlite>::new(FULL_SELECT_COLUMNS);
                select.push(" WHERE id = ").push_bind(id);
                let row: Option<LogRow> = select
                    .build_query_as()
                    .fetch_optional(pool)
                    .await
                    .map_err(|error| {
                        RequestLogStoreError::dependency(format!(
                            "sqlite request log fetch: {error}"
                        ))
                    })?;
                Ok(row.map(LogRow::into_request_log_row))
            }
            #[cfg(feature = "postgres")]
            LogStorePool::Postgres(pool) => {
                let mut select = sqlx::QueryBuilder::<sqlx::Postgres>::new(FULL_SELECT_COLUMNS);
                select.push(" WHERE id = ").push_bind(id);
                let row: Option<LogRow> = select
                    .build_query_as()
                    .fetch_optional(pool)
                    .await
                    .map_err(|error| {
                        RequestLogStoreError::dependency(format!(
                            "postgres request log fetch: {error}"
                        ))
                    })?;
                Ok(row.map(LogRow::into_request_log_row))
            }
        }
    }
}

#[derive(sqlx::FromRow)]
struct LogRow {
    id: String,
    trace_id: String,
    request_id: String,
    tenant_id: Option<String>,
    user_id: Option<String>,
    user_name: Option<String>,
    api_surface: String,
    path: String,
    method: String,
    operation_id: Option<String>,
    service: Option<String>,
    environment: Option<String>,
    auth_mode: Option<String>,
    status_code: Option<i32>,
    duration_ms: Option<i32>,
    error_code: Option<i32>,
    failed_stage: Option<String>,
    query_params: Option<String>,
    request_headers: Option<String>,
    client_ip_hash: Option<String>,
    client_ip_masked: Option<String>,
    request_body: Option<String>,
    response_body: Option<String>,
    created_at: i64,
    expires_at: Option<i64>,
}

impl LogRow {
    fn into_request_log_row(self) -> RequestLogRow {
        RequestLogRow {
            id: self.id,
            record: RequestLogRecord {
                trace_id: self.trace_id,
                request_id: self.request_id,
                tenant_id: self.tenant_id,
                user_id: self.user_id,
                user_name: self.user_name,
                api_surface: LogApiSurface::parse(&self.api_surface),
                path: self.path,
                retention: None,
                method: self.method,
                operation_id: self.operation_id,
                service: self.service,
                environment: self.environment,
                auth_mode: self.auth_mode,
                status_code: self.status_code.and_then(|value| u16::try_from(value).ok()),
                duration_ms: self.duration_ms.and_then(|value| u64::try_from(value).ok()),
                error_code: self.error_code,
                failed_stage: self.failed_stage,
                query_params: self.query_params,
                request_headers: self.request_headers,
                client_ip_hash: self.client_ip_hash,
                client_ip_masked: self.client_ip_masked,
                request_body: self.request_body,
                response_body: self.response_body,
            },
            created_at: self.created_at,
            expires_at: self.expires_at,
        }
    }
}

const LIST_SELECT_COLUMNS: &str = "SELECT id, trace_id, request_id, tenant_id, user_id, \
     user_name, api_surface, path, method, operation_id, service, environment, auth_mode, \
     status_code, duration_ms, error_code, failed_stage, query_params, request_headers, \
     client_ip_hash, client_ip_masked, NULL AS request_body, NULL AS response_body, \
     created_at, expires_at \
     FROM log_request";

const FULL_SELECT_COLUMNS: &str = "SELECT id, trace_id, request_id, tenant_id, user_id, \
     user_name, api_surface, path, method, operation_id, service, environment, auth_mode, \
     status_code, duration_ms, error_code, failed_stage, query_params, request_headers, \
     client_ip_hash, client_ip_masked, request_body, response_body, created_at, expires_at \
     FROM log_request";

/// Strict keyset seek shared by both engines: everything ordered strictly after
/// `(created_at DESC, id DESC)`.
///
/// Written as a ROW comparison, not as the equivalent `col < a OR (col = a AND
/// id < b)` expansion. The expanded form is only a *filter* to the planner: on
/// a 5 M-row table it degraded a deep page from 1.8 ms to 2.7 s because the
/// index was walked from the newest row checking every candidate. A ROW
/// comparison is recognised as an `Index Cond` by SQLite and PostgreSQL alike,
/// so the index range starts at the cursor and the cost stays proportional to
/// `page_size`. `(created_at, id)` is a strict total order here (`id` is the
/// primary key), so no row can be skipped or repeated between pages.
macro_rules! push_keyset_seek {
    ($qb:expr, $cursor:expr) => {{
        let cursor = $cursor;
        $qb.push(" AND (created_at, id) < (")
            .push_bind(cursor.created_at)
            .push(", ")
            .push_bind(cursor.id.clone())
            .push(")");
    }};
}

#[cfg(feature = "sqlite")]
async fn list_sqlite(
    pool: &sqlx::SqlitePool,
    query: &RequestLogListQuery,
) -> Result<RequestLogPage, RequestLogStoreError> {
    let mut select =
        sqlx::QueryBuilder::<sqlx::Sqlite>::new(LIST_SELECT_COLUMNS.to_owned() + " WHERE 1=1");
    push_filters_sqlite(&mut select, query);
    if let Some(cursor) = &query.cursor {
        push_keyset_seek!(select, cursor);
    }
    select.push(" ORDER BY created_at DESC, id DESC");
    // Fetch one extra row to detect a following page without a second query.
    select
        .push(" LIMIT ")
        .push_bind(query.page_size.saturating_add(1));
    if !query.keyset {
        select.push(" OFFSET ").push_bind(query.offset());
    }

    let mut rows: Vec<LogRow> = select
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|error| RequestLogStoreError::dependency(format!("sqlite request log list: {error}")))?;
    let page_size = usize::try_from(query.page_size).unwrap_or(usize::MAX);
    let has_more = rows.len() > page_size;
    rows.truncate(page_size);
    let next_cursor = rows.last().map(|row| RequestLogCursor {
        created_at: row.created_at,
        id: row.id.clone(),
    });
    // A keyset read answers from `has_more`/`next_cursor` and never pays the
    // full-set aggregate; a page-number read reports its exact total.
    let total = if query.keyset {
        0
    } else {
        let mut count =
            sqlx::QueryBuilder::<sqlx::Sqlite>::new("SELECT COUNT(*) FROM log_request WHERE 1=1");
        push_filters_sqlite(&mut count, query);
        count
            .build_query_scalar()
            .fetch_one(pool)
            .await
            .map_err(|error| {
                RequestLogStoreError::dependency(format!("sqlite request log count: {error}"))
            })?
    };
    Ok(RequestLogPage {
        items: rows.into_iter().map(LogRow::into_request_log_row).collect(),
        total,
        has_more,
        next_cursor,
    })
}

#[cfg(feature = "postgres")]
async fn list_postgres(
    pool: &sqlx::PgPool,
    query: &RequestLogListQuery,
) -> Result<RequestLogPage, RequestLogStoreError> {
    let mut select =
        sqlx::QueryBuilder::<sqlx::Postgres>::new(LIST_SELECT_COLUMNS.to_owned() + " WHERE 1=1");
    push_filters_postgres(&mut select, query);
    if let Some(cursor) = &query.cursor {
        push_keyset_seek!(select, cursor);
    }
    select.push(" ORDER BY created_at DESC, id DESC");
    // Fetch one extra row to detect a following page without a second query.
    select
        .push(" LIMIT ")
        .push_bind(query.page_size.saturating_add(1));
    if !query.keyset {
        select.push(" OFFSET ").push_bind(query.offset());
    }

    let mut rows: Vec<LogRow> = select
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|error| RequestLogStoreError::dependency(format!("postgres request log list: {error}")))?;
    let page_size = usize::try_from(query.page_size).unwrap_or(usize::MAX);
    let has_more = rows.len() > page_size;
    rows.truncate(page_size);
    let next_cursor = rows.last().map(|row| RequestLogCursor {
        created_at: row.created_at,
        id: row.id.clone(),
    });
    // A keyset read answers from `has_more`/`next_cursor` and never pays the
    // full-set aggregate; a page-number read reports its exact total.
    let total = if query.keyset {
        0
    } else {
        let mut count = sqlx::QueryBuilder::<sqlx::Postgres>::new(
            "SELECT COUNT(*) FROM log_request WHERE 1=1",
        );
        push_filters_postgres(&mut count, query);
        count
            .build_query_scalar()
            .fetch_one(pool)
            .await
            .map_err(|error| {
                RequestLogStoreError::dependency(format!("postgres request log count: {error}"))
            })?
    };
    Ok(RequestLogPage {
        items: rows.into_iter().map(LogRow::into_request_log_row).collect(),
        total,
        has_more,
        next_cursor,
    })
}

/// Leading half of the one-row status-class and duration aggregate over
/// `log_request`.
///
/// The `filtered` CTE contains the filter predicate exactly once, so the
/// status-class counts and the duration statistics describe the same rows. The
/// trailing [`STATUS_SUMMARY_SELECT`] then computes:
///
/// * total and per-class counts with `COUNT(CASE ...)`, portable across SQLite
///   and PostgreSQL and `0` (never `NULL`) when nothing matches;
/// * the duration sample count, sum, and maximum, which only consider rows with
///   a recorded `duration_ms`;
/// * the nearest-rank p95, taken as the rank-`ceil(0.95 * n)` duration. It is
///   read with `ORDER BY duration_ms LIMIT 1 OFFSET <rank - 1>` rather than by
///   ranking every row with `ROW_NUMBER()` / `COUNT(*) OVER ()`: the window
///   form materialises and sorts the entire filtered set, which was measured at
///   ~15 s on 5 M rows, while the offset form stops at the target rank.
///
/// Averages are deliberately not computed in SQL: SQLite returns a floating
/// point mean while PostgreSQL returns `numeric`, so the mean is rounded from
/// the integer sum and count in [`RequestLogDurationSummary::from_aggregate`].
const STATUS_SUMMARY_PREFIX: &str = "WITH filtered AS (SELECT status_code, duration_ms \
     FROM log_request WHERE 1=1";

/// Trailing half of [`STATUS_SUMMARY_PREFIX`]; `CAST(... AS BIGINT)` keeps the
/// decoded column types identical on SQLite (`INTEGER`) and PostgreSQL
/// (`int8`), and the casts of nullable columns stay `NULL` for an empty set.
const STATUS_SUMMARY_SELECT: &str = ") SELECT COUNT(*) AS total, \
     COUNT(CASE WHEN status_code BETWEEN 200 AND 299 THEN 1 END) AS success, \
     COUNT(CASE WHEN status_code BETWEEN 300 AND 399 THEN 1 END) AS redirection, \
     COUNT(CASE WHEN status_code BETWEEN 400 AND 499 THEN 1 END) AS client_error, \
     COUNT(CASE WHEN status_code BETWEEN 500 AND 599 THEN 1 END) AS server_error, \
     COUNT(CASE WHEN status_code IS NULL OR status_code < 200 OR status_code > 599 THEN 1 END) \
     AS unclassified, \
     COUNT(duration_ms) AS duration_count, \
     CAST(COALESCE(SUM(duration_ms), 0) AS BIGINT) AS duration_sum, \
     CAST(MAX(duration_ms) AS BIGINT) AS duration_max, \
     CAST((SELECT duration_ms FROM filtered \
           WHERE duration_ms IS NOT NULL \
           ORDER BY duration_ms \
           LIMIT 1 OFFSET ( \
               SELECT (COUNT(duration_ms) * 95 + 99) / 100 - 1 FROM filtered \
           )) AS BIGINT) AS duration_p95 \
     FROM filtered";

/// Decoded aggregate row: status-class counts, then the duration sample count,
/// duration sum, maximum, and nearest-rank p95 (`NULL` when no row recorded a
/// duration).
type StatusAggregateRow = (
    i64,
    i64,
    i64,
    i64,
    i64,
    i64,
    i64,
    i64,
    Option<i64>,
    Option<i64>,
);

fn status_summary_from(row: StatusAggregateRow) -> RequestLogStatusSummary {
    let (
        total,
        success,
        redirection,
        client_error,
        server_error,
        unclassified,
        duration_count,
        duration_sum,
        duration_max,
        duration_p95,
    ) = row;
    RequestLogStatusSummary {
        total,
        success,
        redirection,
        client_error,
        server_error,
        unclassified,
        duration: RequestLogDurationSummary::from_aggregate(
            duration_count,
            duration_sum,
            duration_max,
            duration_p95,
        ),
    }
}

#[cfg(feature = "sqlite")]
async fn summarize_sqlite(
    pool: &sqlx::SqlitePool,
    query: &RequestLogListQuery,
) -> Result<RequestLogStatusSummary, RequestLogStoreError> {
    let mut aggregate = sqlx::QueryBuilder::<sqlx::Sqlite>::new(STATUS_SUMMARY_PREFIX);
    push_filters_sqlite(&mut aggregate, query);
    aggregate.push(STATUS_SUMMARY_SELECT);
    let row: StatusAggregateRow = aggregate
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|error| {
            RequestLogStoreError::dependency(format!("sqlite request log status summary: {error}"))
        })?;
    Ok(status_summary_from(row))
}

#[cfg(feature = "postgres")]
async fn summarize_postgres(
    pool: &sqlx::PgPool,
    query: &RequestLogListQuery,
) -> Result<RequestLogStatusSummary, RequestLogStoreError> {
    let mut aggregate = sqlx::QueryBuilder::<sqlx::Postgres>::new(STATUS_SUMMARY_PREFIX);
    push_filters_postgres(&mut aggregate, query);
    aggregate.push(STATUS_SUMMARY_SELECT);
    let row: StatusAggregateRow = aggregate
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|error| {
            RequestLogStoreError::dependency(format!("postgres request log status summary: {error}"))
        })?;
    Ok(status_summary_from(row))
}

/// Builds a `LIKE` pattern for a literal path prefix.
///
/// `%`, `_`, and the escape character `\` are escaped so the input is matched
/// literally, then `%` is appended so the pattern only constrains the prefix.
fn like_prefix_pattern(prefix: &str) -> String {
    let mut pattern = String::with_capacity(prefix.len() + 1);
    for character in prefix.chars() {
        if matches!(character, '\\' | '%' | '_') {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    pattern.push('%');
    pattern
}

/// Pushes optional equality/range filters. Conditions are appended only when the
/// filter is present — a `NULL` bind would silently drop rows from comparisons.
#[cfg(feature = "sqlite")]
fn push_filters_sqlite(
    qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>,
    query: &RequestLogListQuery,
) {
    if let Some(value) = &query.trace_id {
        qb.push(" AND trace_id = ").push_bind(value);
    }
    if let Some(value) = &query.request_id {
        qb.push(" AND request_id = ").push_bind(value);
    }
    if let Some(value) = &query.path_prefix {
        qb.push(" AND path LIKE ")
            .push_bind(like_prefix_pattern(value))
            .push(" ESCAPE '\\'");
    }
    if let Some(value) = &query.tenant_id {
        qb.push(" AND tenant_id = ").push_bind(value);
    }
    if let Some(surface) = &query.api_surface {
        qb.push(" AND api_surface = ").push_bind(surface.as_str());
    }
    if let Some(value) = &query.method {
        qb.push(" AND method = ").push_bind(value.as_str());
    }
    if let Some(value) = &query.operation_id {
        qb.push(" AND operation_id = ").push_bind(value);
    }
    if let Some(value) = &query.service {
        qb.push(" AND service = ").push_bind(value);
    }
    if let Some(status) = query.status_code {
        qb.push(" AND status_code = ").push_bind(i32::from(status));
    }
    if let Some(status_class) = query.status_class {
        qb.push(" AND status_code BETWEEN ")
            .push_bind(i32::from(status_class.lower_bound()))
            .push(" AND ")
            .push_bind(i32::from(status_class.upper_bound()));
    }
    if let Some(min) = query.duration_min {
        qb.push(" AND duration_ms >= ").push_bind(min);
    }
    if let Some(max) = query.duration_max {
        qb.push(" AND duration_ms <= ").push_bind(max);
    }
    if let Some(from) = query.created_from {
        qb.push(" AND created_at >= ").push_bind(from);
    }
    if let Some(to) = query.created_to {
        qb.push(" AND created_at <= ").push_bind(to);
    }
}

#[cfg(feature = "postgres")]
fn push_filters_postgres(
    qb: &mut sqlx::QueryBuilder<sqlx::Postgres>,
    query: &RequestLogListQuery,
) {
    if let Some(value) = &query.trace_id {
        qb.push(" AND trace_id = ").push_bind(value);
    }
    if let Some(value) = &query.request_id {
        qb.push(" AND request_id = ").push_bind(value);
    }
    if let Some(value) = &query.path_prefix {
        qb.push(" AND path LIKE ")
            .push_bind(like_prefix_pattern(value))
            .push(" ESCAPE '\\'");
    }
    if let Some(value) = &query.tenant_id {
        qb.push(" AND tenant_id = ").push_bind(value);
    }
    if let Some(surface) = &query.api_surface {
        qb.push(" AND api_surface = ").push_bind(surface.as_str());
    }
    if let Some(value) = &query.method {
        qb.push(" AND method = ").push_bind(value.as_str());
    }
    if let Some(value) = &query.operation_id {
        qb.push(" AND operation_id = ").push_bind(value);
    }
    if let Some(value) = &query.service {
        qb.push(" AND service = ").push_bind(value);
    }
    if let Some(status) = query.status_code {
        qb.push(" AND status_code = ").push_bind(i32::from(status));
    }
    if let Some(status_class) = query.status_class {
        qb.push(" AND status_code BETWEEN ")
            .push_bind(i32::from(status_class.lower_bound()))
            .push(" AND ")
            .push_bind(i32::from(status_class.upper_bound()));
    }
    if let Some(min) = query.duration_min {
        qb.push(" AND duration_ms >= ").push_bind(min);
    }
    if let Some(max) = query.duration_max {
        qb.push(" AND duration_ms <= ").push_bind(max);
    }
    if let Some(from) = query.created_from {
        qb.push(" AND created_at >= ").push_bind(from);
    }
    if let Some(to) = query.created_to {
        qb.push(" AND created_at <= ").push_bind(to);
    }
}
