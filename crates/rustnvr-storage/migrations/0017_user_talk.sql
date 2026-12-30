-- The account may talk through the cameras' loudspeakers (ONVIF backchannel):
-- 1 yes. Administrators always may; this is for viewers.
ALTER TABLE users ADD COLUMN talk INTEGER NOT NULL DEFAULT 0;
