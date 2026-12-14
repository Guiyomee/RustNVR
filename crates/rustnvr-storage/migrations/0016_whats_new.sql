-- Last release whose « Quoi de neuf » the account has seen (`2026.12.02`).
-- NULL: none yet, the account is shown the running version only.
ALTER TABLE users ADD COLUMN last_seen_version TEXT;
