-- sdkwork:migration
-- id: 0003_log_request_list_indexes
-- engine: postgres
-- module: sdkwork-log
-- purpose: Serve the request-log list as a keyset seek on the API's sort key.
--   The list orders by `(created_at DESC, id DESC)` and pages with a
--   `(created_at, id) < (cursor)` ROW comparison. The baseline index is on
--   `(created_at)` alone, which covers the order but not the seek tuple, and
--   the console also filters on status class, tenant, and API surface without
--   an index for any of them.
-- reversible: true
-- rollback: down-migration
-- transactional: true
-- lock: share
-- lock_timeout: 5s
-- statement_timeout: 0
-- expected_table_size: log_request grows with request volume; 5 M rows is a
--   normal month for a mid-size install, so every index is a single sequential
--   build per table.
-- write_traffic_impact: SHARE blocks INSERT/UPDATE for the duration of each
--   build. The log writer is a fire-and-forget middleware path, so schedule the
--   build during a low-traffic window.
-- observability: watch `pg_stat_progress_create_index` during the build and
--   `pg_stat_all_indexes` afterwards.
-- cancellation: a plain CREATE INDEX rolls back completely when cancelled.

-- Replace the single-column sort index with the full seek tuple, so the keyset
-- ROW comparison is an index condition instead of a filter.
DROP INDEX IF EXISTS idx_log_request_created;
CREATE INDEX IF NOT EXISTS idx_log_request_created
    ON log_request (created_at, id);

-- Status-class and exact-code filtering, keeping the list order available.
CREATE INDEX IF NOT EXISTS idx_log_request_status_created
    ON log_request (status_code, created_at DESC, id DESC);

-- Tenant- and surface-scoped reads, which are the console's other common views.
CREATE INDEX IF NOT EXISTS idx_log_request_tenant_created
    ON log_request (tenant_id, created_at DESC, id DESC);

CREATE INDEX IF NOT EXISTS idx_log_request_surface_created
    ON log_request (api_surface, created_at DESC, id DESC);

ANALYZE log_request;
