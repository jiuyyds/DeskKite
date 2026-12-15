-- Persist private RFC1918 LAN IP candidates for same-account and temp-pairing LAN direct connection

ALTER TABLE devices ADD COLUMN lan_ips TEXT;
ALTER TABLE temp_pairings ADD COLUMN host_lan_ips TEXT;
