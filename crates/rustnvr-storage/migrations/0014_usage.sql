-- Resource use per minute for the statistics page (7 days kept). scope ''
-- is the whole server, else a camera id. Each measure is a mean and a
-- peak over the minute (NULL: not measured for this scope).
CREATE TABLE usage_minutes (
    minute_ms INTEGER NOT NULL,
    scope TEXT NOT NULL,
    cpu_mean REAL, cpu_peak REAL,
    mem_mean REAL, mem_peak REAL,
    kbps_mean REAL, kbps_peak REAL,
    gpu_mean REAL, gpu_peak REAL,
    host_cpu_mean REAL, host_cpu_peak REAL,
    host_mem_mean REAL, host_mem_peak REAL,
    ai_count INTEGER NOT NULL DEFAULT 0,
    ai_ms REAL NOT NULL DEFAULT 0,
    PRIMARY KEY (minute_ms, scope)
) WITHOUT ROWID;
