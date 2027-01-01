-- Traffic of the network interface of the default route, kbit/s (server
-- scope only): received and sent, mean and peak over the minute.
ALTER TABLE usage_minutes ADD COLUMN net_rx_mean REAL;
ALTER TABLE usage_minutes ADD COLUMN net_rx_peak REAL;
ALTER TABLE usage_minutes ADD COLUMN net_tx_mean REAL;
ALTER TABLE usage_minutes ADD COLUMN net_tx_peak REAL;
