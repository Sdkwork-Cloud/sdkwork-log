-- sdkwork:migration
-- id: 0003_log_request_list_indexes
-- engine: postgres
-- module: sdkwork-log
-- purpose: Drop the request-log list indexes added by the up migration and
--   restore the original single-column `(created_at)` sort index.
-- reversible: true
-- rollback: not-applicable (this is the rollback)
-- transactional: true
-- lock: share
-- lock_timeout: 5s
-- statement_timeout: 0

DROP INDEX IF EXISTS idx_log_request_status_created;
DROP INDEX IF EXISTS idx_log_request_tenant_created;
DROP INDEX IF EXISTS idx_log_request_surface_created;

DROP INDEX IF EXISTS idx_log_request_created;
CREATE INDEX IF NOT EXISTS idx_log_request_created
    ON log_request (created_at);
