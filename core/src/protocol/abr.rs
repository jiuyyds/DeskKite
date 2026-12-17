//! Live stream bitrate and resolution control. Each step represents a 500 ms window.

pub fn clamp_bitrate(kbps: u32) -> u32 {
    kbps.clamp(400, 80_000)
}

pub fn bitrate_ceiling(kbps: u32, auto_abr: bool) -> u32 {
    if auto_abr {
        if kbps >= 25_000 {
            65_000
        } else {
            kbps.max(16_000)
        }
    } else {
        clamp_bitrate(kbps)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbrStepOutcome {
    pub next_bitrate_kbps: Option<u32>,
    pub next_res_cap: Option<(u32, u32)>,
}

/// Real-time AIMD bitrate & resolution controller driven by WebSocket send latency,
/// in-flight backpressure, and client decode queue depth.
pub struct AbrController {
    min_kbps: u32,
    max_kbps: u32,
    current_kbps: u32,
    low_bw_streak: u32,
    clean_streak: u32,
    auto_downscaled: bool,
}

impl AbrController {
    pub fn new(initial_kbps: u32, max_kbps: u32) -> Self {
        Self::with_downscaled(initial_kbps, max_kbps, false)
    }

    pub fn with_downscaled(initial_kbps: u32, max_kbps: u32, auto_downscaled: bool) -> Self {
        let max_c = clamp_bitrate(max_kbps);
        let cur = initial_kbps.clamp(400, max_c);
        Self {
            min_kbps: 400,
            max_kbps: max_c,
            current_kbps: cur,
            low_bw_streak: 0,
            clean_streak: 0,
            auto_downscaled,
        }
    }

    pub fn current_kbps(&self) -> u32 {
        self.current_kbps
    }

    pub fn reset(&mut self, bitrate_kbps: u32, max_kbps: u32, clear_downscale: bool) {
        self.max_kbps = clamp_bitrate(max_kbps);
        self.current_kbps = bitrate_kbps.clamp(self.min_kbps, self.max_kbps);
        self.low_bw_streak = 0;
        self.clean_streak = 0;
        if clear_downscale {
            self.auto_downscaled = false;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        skipped_frames: u32,
        encoded_frames: u32,
        in_flight: u32,
        last_send_ms: u32,
        client_decode_queue: u32,
        interval_ms: u32,
        enc_w: u32,
        src_w: u32,
        user_res_locked: bool,
    ) -> AbrStepOutcome {
        let mut out = AbrStepOutcome {
            next_bitrate_kbps: None,
            next_res_cap: None,
        };

        let is_lan = self.max_kbps >= 25_000;
        let send_congestion_ms = if is_lan {
            interval_ms.saturating_mul(2).max(40)
        } else {
            interval_ms.saturating_mul(2).max(35)
        };
        let send_clean_ms = if is_lan {
            interval_ms.max(16)
        } else {
            interval_ms.max(12)
        };

        let congested = if is_lan {
            skipped_frames >= 2
                || in_flight >= 4
                || last_send_ms > send_congestion_ms
                || client_decode_queue >= 4
        } else {
            skipped_frames >= 2
                || in_flight >= 3
                || last_send_ms > send_congestion_ms
                || client_decode_queue >= 3
        };

        let clean = if is_lan {
            skipped_frames == 0
                && in_flight <= 1
                && last_send_ms <= send_clean_ms
                && client_decode_queue <= 2
                && encoded_frames > 0
        } else {
            skipped_frames == 0
                && in_flight <= 1
                && last_send_ms <= send_clean_ms
                && client_decode_queue <= 1
                && encoded_frames > 0
        };

        if congested {
            self.clean_streak = 0;
            let floor = if is_lan {
                8_000.min(self.max_kbps).max(self.min_kbps)
            } else {
                self.min_kbps
            };
            let next = if is_lan {
                ((self.current_kbps * 85) / 100).max(floor)
            } else {
                ((self.current_kbps * 80) / 100).max(floor)
            };
            if next != self.current_kbps {
                self.current_kbps = next;
                out.next_bitrate_kbps = Some(next);
            }
            self.low_bw_streak = self.low_bw_streak.saturating_add(1);

            if !is_lan && !user_res_locked && self.low_bw_streak >= 8 {
                if enc_w > 1920 && self.current_kbps <= 1500 {
                    self.auto_downscaled = true;
                    self.low_bw_streak = 0;
                    out.next_res_cap = Some((1920, 1080));
                } else if enc_w > 1280 && self.current_kbps <= 750 {
                    self.auto_downscaled = true;
                    self.low_bw_streak = 0;
                    out.next_res_cap = Some((1280, 720));
                }
            }
            return out;
        }

        if clean {
            self.low_bw_streak = 0;
            self.clean_streak = self.clean_streak.saturating_add(1);

            let needed_clean = if is_lan { 2 } else { 3 };
            if self.clean_streak >= needed_clean {
                let next = if is_lan {
                    ((self.current_kbps * 118) / 100 + 500).min(self.max_kbps)
                } else {
                    ((self.current_kbps * 115) / 100 + 250).min(self.max_kbps)
                };
                if next > self.current_kbps {
                    self.current_kbps = next;
                    out.next_bitrate_kbps = Some(next);
                }
            }

            if !user_res_locked && self.auto_downscaled && self.clean_streak >= 12 {
                if enc_w <= 1280 && src_w > 1920 && self.current_kbps >= 3000 {
                    self.clean_streak = 0;
                    out.next_res_cap = Some((1920, 1080));
                } else if (enc_w <= 1280
                    && (1281..=1920).contains(&src_w)
                    && self.current_kbps >= 3000)
                    || (enc_w <= 1920 && src_w > 1920 && self.current_kbps >= 5000)
                {
                    self.clean_streak = 0;
                    self.auto_downscaled = false;
                    out.next_res_cap = Some((0, 0));
                }
            }
            return out;
        }

        self.low_bw_streak = 0;
        self.clean_streak = 0;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abr_drops_fast_on_congestion_and_clamps_floor() {
        let mut abr = AbrController::new(6000, 16000);
        let out = abr.step(2, 10, 3, 45, 0, 16, 2560, 2560, false);
        assert_eq!(out.next_bitrate_kbps, Some(4800));
        assert_eq!(abr.current_kbps(), 4800);

        for _ in 0..25 {
            let _ = abr.step(2, 0, 3, 80, 3, 16, 2560, 2560, false);
        }
        assert_eq!(abr.current_kbps(), 400);
    }

    #[test]
    fn abr_downscales_after_sustained_congestion_and_upscales_when_clean() {
        let mut abr = AbrController::new(1800, 16000);
        let mut downscale = None;
        for _ in 0..9 {
            let o = abr.step(2, 5, 3, 45, 3, 16, 2560, 2560, false);
            if o.next_res_cap.is_some() {
                downscale = o.next_res_cap;
            }
        }
        assert_eq!(downscale, Some((1920, 1080)));
        assert!(abr.current_kbps() <= 1500);

        // Sustained clean windows gradually raise bitrate and eventually restore native 0x0
        let mut restored = None;
        for _ in 0..20 {
            let o = abr.step(0, 30, 0, 4, 0, 16, 1920, 2560, false);
            if o.next_res_cap.is_some() {
                restored = o.next_res_cap;
            }
        }
        assert!(abr.current_kbps() >= 5000);
        assert_eq!(restored, Some((0, 0)));
    }

    #[test]
    fn locked_resolution_survives_congestion_and_reset_clears_streaks() {
        let mut abr = AbrController::new(1200, 10000);
        for _ in 0..12 {
            let step = abr.step(0, 1, 0, 0, 3, 16, 2560, 2560, true);
            assert!(step.next_res_cap.is_none());
        }
        assert_eq!(abr.current_kbps(), 400);
        abr.reset(1200, 1300, true);
        for _ in 0..2 {
            let step = abr.step(0, 8, 0, 4, 0, 16, 2560, 2560, false);
            assert_eq!(step.next_bitrate_kbps, None);
        }
        let step = abr.step(0, 8, 0, 4, 0, 16, 2560, 2560, false);
        assert_eq!(step.next_bitrate_kbps, Some(1300));
    }

    #[test]
    fn lan_tier_unlocks_high_ceiling_and_ignores_minor_bursts() {
        assert_eq!(bitrate_ceiling(35_000, true), 65_000);
        assert_eq!(bitrate_ceiling(16_000, true), 16_000);
        assert_eq!(bitrate_ceiling(35_000, false), 35_000);

        let mut abr = AbrController::new(35_000, 65_000);
        // Transient single skipped frame or 2 in-flight frames on LAN must NOT slash bitrate
        let mild = abr.step(1, 28, 2, 20, 2, 16, 2560, 2560, false);
        assert_eq!(mild.next_bitrate_kbps, None);
        assert_eq!(abr.current_kbps(), 35_000);

        // Two clean windows ramp LAN bitrate upward rapidly
        let _ = abr.step(0, 30, 1, 10, 1, 16, 2560, 2560, false);
        let up = abr.step(0, 30, 1, 10, 1, 16, 2560, 2560, false);
        assert!(up.next_bitrate_kbps.unwrap() > 40_000);
    }

    #[test]
    fn initial_auto_downscaled_session_recovers_to_native_2k() {
        let mut abr = AbrController::with_downscaled(3000, 16000, true);
        let mut restored = None;
        for _ in 0..15 {
            let o = abr.step(0, 30, 0, 6, 0, 16, 1920, 2560, false);
            if o.next_res_cap.is_some() {
                restored = o.next_res_cap;
            }
        }
        assert!(abr.current_kbps() >= 5000);
        assert_eq!(restored, Some((0, 0)));
    }
}
