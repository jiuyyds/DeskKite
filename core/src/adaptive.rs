use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityTierId {
    Lan,
    Ultra,
    High,
    Balanced,
    Smooth,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QualityTier {
    pub id: QualityTierId,
    pub label: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub require_p2p: bool,
    pub min_throughput_mbps: f64,
    pub max_rtt_ms: f64,
    pub max_packet_loss_pct: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QualityTierSpec {
    pub id: QualityTierId,
    pub label: &'static str,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub require_p2p: bool,
    pub min_throughput_mbps: f64,
    pub max_rtt_ms: f64,
    pub max_packet_loss_pct: f64,
}

impl QualityTierSpec {
    pub fn to_tier(&self) -> QualityTier {
        QualityTier {
            id: self.id,
            label: self.label.to_string(),
            width: self.width,
            height: self.height,
            fps: self.fps,
            bitrate_kbps: self.bitrate_kbps,
            require_p2p: self.require_p2p,
            min_throughput_mbps: self.min_throughput_mbps,
            max_rtt_ms: self.max_rtt_ms,
            max_packet_loss_pct: self.max_packet_loss_pct,
        }
    }
}

pub const LAN_ULTRA_TIER: QualityTierSpec = QualityTierSpec {
    id: QualityTierId::Lan,
    label: "局域网超清 (原生60fps · 35M)",
    width: 0,
    height: 0,
    fps: 60,
    bitrate_kbps: 35_000,
    require_p2p: true,
    min_throughput_mbps: 35.0,
    max_rtt_ms: 20.0,
    max_packet_loss_pct: 0.5,
};

pub const QUALITY_TIERS: [QualityTierSpec; 4] = [
    QualityTierSpec {
        id: QualityTierId::Ultra,
        label: "原画 (原生60fps)",
        width: 0,
        height: 0,
        fps: 60,
        bitrate_kbps: 16_000,
        require_p2p: true,
        min_throughput_mbps: 20.0,
        max_rtt_ms: 60.0,
        max_packet_loss_pct: 0.5,
    },
    QualityTierSpec {
        id: QualityTierId::High,
        label: "高清 (原生60fps)",
        width: 0,
        height: 0,
        fps: 60,
        bitrate_kbps: 6_000,
        require_p2p: false,
        min_throughput_mbps: 8.0,
        max_rtt_ms: 100.0,
        max_packet_loss_pct: 1.5,
    },
    QualityTierSpec {
        id: QualityTierId::Balanced,
        label: "均衡 (1080p60)",
        width: 1920,
        height: 1080,
        fps: 60,
        bitrate_kbps: 3_000,
        require_p2p: false,
        min_throughput_mbps: 3.5,
        max_rtt_ms: 160.0,
        max_packet_loss_pct: 2.5,
    },
    QualityTierSpec {
        id: QualityTierId::Smooth,
        label: "流畅保底 (720p30)",
        width: 1280,
        height: 720,
        fps: 30,
        bitrate_kbps: 1_200,
        require_p2p: false,
        min_throughput_mbps: 0.0,
        max_rtt_ms: f64::INFINITY,
        max_packet_loss_pct: f64::INFINITY,
    },
];

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct NetworkSample {
    pub is_p2p: bool,
    pub throughput_mbps: f64,
    pub rtt_ms: f64,
    pub packet_loss_pct: f64,
}

pub fn select_best_tier_index(sample: NetworkSample) -> usize {
    for (idx, tier) in QUALITY_TIERS.iter().enumerate() {
        if tier.require_p2p && !sample.is_p2p {
            continue;
        }
        if sample.throughput_mbps < tier.min_throughput_mbps {
            continue;
        }
        if sample.rtt_ms > tier.max_rtt_ms {
            continue;
        }
        if sample.packet_loss_pct > tier.max_packet_loss_pct {
            continue;
        }
        return idx;
    }
    QUALITY_TIERS.len() - 1
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdaptiveAction {
    Steady,
    HoldDegrading,
    HoldRecovering,
    Downgrade,
    Upgrade,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdaptiveDecision {
    pub changed: bool,
    pub action: AdaptiveAction,
    pub from: QualityTierId,
    pub to: QualityTierId,
    pub tier: QualityTier,
}

/// Hysteresis controller preventing rapid oscillation when network bandwidth fluctuates.
#[derive(Debug, Clone)]
pub struct AdaptiveQualityController {
    tier_index: usize,
    downgrade_streak_required: u32,
    upgrade_streak_required: u32,
    upgrade_cooldown_ms: u64,
    last_switch_at_ms: u64,
    worse_streak: u32,
    better_streak: u32,
}

impl AdaptiveQualityController {
    pub fn new(initial_sample: NetworkSample, now_ms: u64) -> Self {
        Self::with_config(initial_sample, now_ms, 3, 5, 30_000)
    }

    pub fn with_config(
        initial_sample: NetworkSample,
        now_ms: u64,
        downgrade_streak_required: u32,
        upgrade_streak_required: u32,
        upgrade_cooldown_ms: u64,
    ) -> Self {
        Self {
            tier_index: select_best_tier_index(initial_sample),
            downgrade_streak_required,
            upgrade_streak_required,
            upgrade_cooldown_ms,
            last_switch_at_ms: now_ms,
            worse_streak: 0,
            better_streak: 0,
        }
    }

    pub fn current_tier(&self) -> &'static QualityTierSpec {
        &QUALITY_TIERS[self.tier_index]
    }

    pub fn update(&mut self, sample: NetworkSample, now_ms: u64) -> AdaptiveDecision {
        let recommended = select_best_tier_index(sample);
        let prev_tier = self.current_tier();

        if recommended > self.tier_index {
            self.better_streak = 0;
            self.worse_streak += 1;

            let force_relay_downgrade = !sample.is_p2p && prev_tier.require_p2p;
            if force_relay_downgrade || self.worse_streak >= self.downgrade_streak_required {
                self.tier_index = recommended;
                self.worse_streak = 0;
                self.last_switch_at_ms = now_ms;
                let next_tier = self.current_tier();
                return AdaptiveDecision {
                    changed: true,
                    action: AdaptiveAction::Downgrade,
                    from: prev_tier.id,
                    to: next_tier.id,
                    tier: next_tier.to_tier(),
                };
            }

            return AdaptiveDecision {
                changed: false,
                action: AdaptiveAction::HoldDegrading,
                from: prev_tier.id,
                to: prev_tier.id,
                tier: prev_tier.to_tier(),
            };
        }

        if recommended < self.tier_index {
            self.worse_streak = 0;
            self.better_streak += 1;
            let cooldown_elapsed = now_ms.saturating_sub(self.last_switch_at_ms) >= self.upgrade_cooldown_ms;

            if cooldown_elapsed && self.better_streak >= self.upgrade_streak_required {
                // Step up one tier at a time conservatively.
                self.tier_index = recommended.max(self.tier_index.saturating_sub(1));
                self.better_streak = 0;
                self.last_switch_at_ms = now_ms;
                let next_tier = self.current_tier();
                return AdaptiveDecision {
                    changed: true,
                    action: AdaptiveAction::Upgrade,
                    from: prev_tier.id,
                    to: next_tier.id,
                    tier: next_tier.to_tier(),
                };
            }

            return AdaptiveDecision {
                changed: false,
                action: AdaptiveAction::HoldRecovering,
                from: prev_tier.id,
                to: prev_tier.id,
                tier: prev_tier.to_tier(),
            };
        }

        self.worse_streak = 0;
        self.better_streak = 0;
        AdaptiveDecision {
            changed: false,
            action: AdaptiveAction::Steady,
            from: prev_tier.id,
            to: prev_tier.id,
            tier: prev_tier.to_tier(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_ultra_only_on_good_p2p() {
        let p2p_good = NetworkSample {
            is_p2p: true,
            throughput_mbps: 45.0,
            rtt_ms: 20.0,
            packet_loss_pct: 0.0,
        };
        assert_eq!(QUALITY_TIERS[select_best_tier_index(p2p_good)].id, QualityTierId::Ultra);

        let relay_fast = NetworkSample {
            is_p2p: false,
            throughput_mbps: 45.0,
            rtt_ms: 20.0,
            packet_loss_pct: 0.0,
        };
        assert_eq!(QUALITY_TIERS[select_best_tier_index(relay_fast)].id, QualityTierId::High);
    }

    #[test]
    fn hysteresis_prevents_flapping_and_enforces_cooldown() {
        let mut now = 1_000_000u64;
        let mut ctrl = AdaptiveQualityController::with_config(
            NetworkSample {
                is_p2p: true,
                throughput_mbps: 50.0,
                rtt_ms: 15.0,
                packet_loss_pct: 0.0,
            },
            now,
            3,
            4,
            30_000,
        );
        assert_eq!(ctrl.current_tier().id, QualityTierId::Ultra);

        let dip = NetworkSample {
            is_p2p: true,
            throughput_mbps: 16.0,
            rtt_ms: 75.0,
            packet_loss_pct: 0.2,
        };
        now += 2000;
        assert!(!ctrl.update(dip, now).changed);
        now += 2000;
        assert!(!ctrl.update(dip, now).changed);
        now += 2000;
        let d = ctrl.update(dip, now);
        assert!(d.changed);
        assert_eq!(d.action, AdaptiveAction::Downgrade);
        assert_eq!(d.to, QualityTierId::High);

        // Relay weak network -> Smooth
        let weak = NetworkSample {
            is_p2p: false,
            throughput_mbps: 3.0,
            rtt_ms: 140.0,
            packet_loss_pct: 2.0,
        };
        for _ in 0..2 {
            now += 2000;
            assert!(!ctrl.update(weak, now).changed);
        }
        now += 2000;
        let d2 = ctrl.update(weak, now);
        assert!(d2.changed);
        assert_eq!(d2.to, QualityTierId::Smooth);

        // Recovery before 30s cooldown must not upgrade yet
        let good = NetworkSample {
            is_p2p: true,
            throughput_mbps: 60.0,
            rtt_ms: 12.0,
            packet_loss_pct: 0.0,
        };
        for _ in 0..5 {
            now += 2000;
            assert!(!ctrl.update(good, now).changed);
        }

        // After cooldown, upgrades one step at a time (Smooth -> Balanced)
        now += 25_000;
        let up = ctrl.update(good, now);
        assert!(up.changed);
        assert_eq!(up.action, AdaptiveAction::Upgrade);
        assert_eq!(up.to, QualityTierId::Balanced);
    }
}
