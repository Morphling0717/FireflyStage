use crate::config::YinliangConfig;
use firefly_liveroom::LiveUser;

#[derive(Debug, Clone, PartialEq)]
pub enum VolumeDecision {
    Ignored,
    SetVolume { new_volume: f32, reason: String },
}

/// Evaluate a viewer danmaku for volume control commands (`音量调大` / `音量调小` / `音量 60`).
pub fn evaluate_volume_command(
    cfg: &YinliangConfig,
    raw_text: &str,
    user: &LiveUser,
    current_volume: f32,
) -> VolumeDecision {
    evaluate_volume_command_with_privilege(cfg, raw_text, user, current_volume, false)
}

/// Evaluate a viewer danmaku for volume control commands with explicit privileged UID override.
pub fn evaluate_volume_command_with_privilege(
    cfg: &YinliangConfig,
    raw_text: &str,
    user: &LiveUser,
    current_volume: f32,
    is_privileged: bool,
) -> VolumeDecision {
    if !cfg.enabled && !is_privileged {
        return VolumeDecision::Ignored;
    }

    let permitted = is_privileged
        || user.is_host_or_anchor()
        || (cfg.allow_admin && user.is_admin)
        || (cfg.allow_guard && user.is_guard());
    if !permitted {
        return VolumeDecision::Ignored;
    }

    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return VolumeDecision::Ignored;
    }

    let mut parts = trimmed.splitn(2, |c: char| c.is_whitespace() || c == ':' || c == '：');
    let head = parts.next().unwrap_or_default().trim();
    let arg = parts
        .next()
        .map(|s| s.trim_start_matches(|c: char| c.is_whitespace() || c == ':' || c == '：').trim())
        .unwrap_or_default();

    let min_v = cfg.min_volume.clamp(0.0, 1.0);
    let max_v = cfg.max_volume.clamp(min_v, 1.0);
    let step = cfg.step.clamp(0.01, 0.5);
    let actor = if is_privileged {
        format!("开发者调试账号 {} (UID:{})", user.name, user.uid)
    } else {
        user.name.clone()
    };

    if cfg
        .volume_up_cmd
        .split('|')
        .any(|c| c.trim().eq_ignore_ascii_case(head))
    {
        let next = (current_volume + step).clamp(min_v, max_v);
        return VolumeDecision::SetVolume {
            new_volume: next,
            reason: format!("{actor} 将音量调大至 {}%", (next * 100.0).round() as i32),
        };
    }

    if cfg
        .volume_down_cmd
        .split('|')
        .any(|c| c.trim().eq_ignore_ascii_case(head))
    {
        let next = (current_volume - step).clamp(min_v, max_v);
        return VolumeDecision::SetVolume {
            new_volume: next,
            reason: format!("{actor} 将音量调小至 {}%", (next * 100.0).round() as i32),
        };
    }

    if !arg.is_empty()
        && cfg
            .volume_set_cmd
            .split('|')
            .any(|c| c.trim().eq_ignore_ascii_case(head))
    {
        let cleaned = arg.trim_end_matches('%');
        if let Ok(val) = cleaned.parse::<f32>() {
            let normalized = if val > 1.0 { val / 100.0 } else { val };
            let next = normalized.clamp(min_v, max_v);
            return VolumeDecision::SetVolume {
                new_volume: next,
                reason: format!("{actor} 将音量设为 {}%", (next * 100.0).round() as i32),
            };
        }
    }

    VolumeDecision::Ignored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admin_and_guard_can_adjust_volume_within_bounds() {
        let mut cfg = YinliangConfig::default();
        cfg.enabled = true;
        let admin = LiveUser {
            uid: "1".into(),
            name: "房管A".into(),
            is_anchor: false,
            is_admin: true,
            guard_level: 0,
            medal: None,
        };
        let viewer = LiveUser {
            uid: "2".into(),
            name: "普通观众".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: None,
        };

        assert_eq!(
            evaluate_volume_command(&cfg, "音量调大", &viewer, 0.5),
            VolumeDecision::Ignored
        );

        match evaluate_volume_command(&cfg, "音量调大", &admin, 0.5) {
            VolumeDecision::SetVolume { new_volume, .. } => {
                assert!((new_volume - 0.6).abs() < 1e-4);
            }
            _ => panic!("expected SetVolume"),
        }

        match evaluate_volume_command(&cfg, "音量 85%", &admin, 0.5) {
            VolumeDecision::SetVolume { new_volume, .. } => {
                assert!((new_volume - 0.85).abs() < 1e-4);
            }
            _ => panic!("expected SetVolume"),
        }

        // Clamped to max_volume
        match evaluate_volume_command(&cfg, "音量 200", &admin, 0.5) {
            VolumeDecision::SetVolume { new_volume, .. } => {
                assert!((new_volume - cfg.max_volume).abs() < 1e-4);
            }
            _ => panic!("expected clamped SetVolume"),
        }
    }
}
