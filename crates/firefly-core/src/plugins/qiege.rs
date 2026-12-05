use crate::config::QiegeConfig;
use firefly_liveroom::LiveUser;
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipDecision {
    Ignored,
    SkipNow { reason: String },
    VoteRecorded { current: usize, threshold: usize },
}

/// Evaluate a potential skip command (`切歌` / `下一首`) from a viewer.
pub fn evaluate_skip_command(
    cfg: &QiegeConfig,
    raw_text: &str,
    user: &LiveUser,
    current_requester_uid: Option<&str>,
    voters: &mut HashSet<String>,
) -> SkipDecision {
    evaluate_skip_command_with_privilege(cfg, raw_text, user, current_requester_uid, voters, false)
}

/// Evaluate a potential skip command with explicit privileged UID override.
pub fn evaluate_skip_command_with_privilege(
    cfg: &QiegeConfig,
    raw_text: &str,
    user: &LiveUser,
    current_requester_uid: Option<&str>,
    voters: &mut HashSet<String>,
    is_privileged: bool,
) -> SkipDecision {
    if !cfg.enabled && !is_privileged {
        return SkipDecision::Ignored;
    }
    let head = raw_text.trim().split_whitespace().next().unwrap_or_default();
    if head.is_empty()
        || !cfg
            .commands
            .split('|')
            .any(|c| c.trim().eq_ignore_ascii_case(head))
    {
        return SkipDecision::Ignored;
    }

    if is_privileged {
        return SkipDecision::SkipNow {
            reason: format!("开发者调试账号 {} (UID:{}) 执行切歌", user.name, user.uid),
        };
    }

    if user.is_host_or_anchor() {
        return SkipDecision::SkipNow {
            reason: format!("主播 {} 执行切歌", user.name),
        };
    }

    if cfg.allow_admin && user.is_admin {
        return SkipDecision::SkipNow {
            reason: format!("房管 {} 执行切歌", user.name),
        };
    }

    if cfg.allow_guard && user.is_guard() {
        return SkipDecision::SkipNow {
            reason: format!("大航海 {} 执行切歌", user.name),
        };
    }

    let has_real_uid = !user.uid.is_empty() && user.uid != "0";
    if cfg.allow_requester && has_real_uid && current_requester_uid == Some(user.uid.as_str()) {
        return SkipDecision::SkipNow {
            reason: format!("点播人 {} 主动切歌", user.name),
        };
    }

    if cfg.vote_skip_threshold > 0 {
        let voter_key = if has_real_uid {
            user.uid.clone()
        } else {
            format!("anon:{}", user.name)
        };
        voters.insert(voter_key);
        let count = voters.len();
        if count >= cfg.vote_skip_threshold {
            return SkipDecision::SkipNow {
                reason: format!("投票切歌达成 ({count}/{})", cfg.vote_skip_threshold),
            };
        }
        return SkipDecision::VoteRecorded {
            current: count,
            threshold: cfg.vote_skip_threshold,
        };
    }

    SkipDecision::Ignored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vote_skip_reaches_threshold_and_requester_skips_immediately() {
        let cfg = QiegeConfig::default();
        let mut voters = HashSet::new();

        let u1 = LiveUser {
            uid: "1".into(),
            name: "观众A".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: None,
        };
        let u2 = LiveUser {
            uid: "2".into(),
            name: "观众B".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: None,
        };
        let u3 = LiveUser {
            uid: "3".into(),
            name: "观众C".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: None,
        };

        assert_eq!(
            evaluate_skip_command(&cfg, "切歌", &u1, Some("999"), &mut voters),
            SkipDecision::VoteRecorded {
                current: 1,
                threshold: 3
            }
        );
        // Same user voting twice shouldn't double count
        assert_eq!(
            evaluate_skip_command(&cfg, "切歌", &u1, Some("999"), &mut voters),
            SkipDecision::VoteRecorded {
                current: 1,
                threshold: 3
            }
        );
        assert_eq!(
            evaluate_skip_command(&cfg, "切歌", &u2, Some("999"), &mut voters),
            SkipDecision::VoteRecorded {
                current: 2,
                threshold: 3
            }
        );
        assert!(matches!(
            evaluate_skip_command(&cfg, "切歌", &u3, Some("999"), &mut voters),
            SkipDecision::SkipNow { .. }
        ));

        let mut v2 = HashSet::new();
        assert!(matches!(
            evaluate_skip_command(&cfg, "切歌", &u1, Some("1"), &mut v2),
            SkipDecision::SkipNow { .. }
        ));
    }
}
