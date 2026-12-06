use crate::config::DiangeConfig;
use crate::model::{BlacklistEntry, BlacklistKind, PlaybackMode, QueueItem, RequestPriority};
use firefly_liveroom::LiveUser;
use firefly_miaosic::MediaInfo;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedRequestCommand {
    pub sources: Vec<String>,
    pub keyword: String,
    pub requested_mode: PlaybackMode,
    pub explicit_video_command: bool,
}

/// Stable per-user identity key for cooldowns and per-user queue limits.
/// Prevents masked anonymous Bilibili viewers (`uid == "0"`) from all colliding on a single key.
pub fn user_tracking_key(user: &LiveUser) -> String {
    if !user.uid.is_empty() && user.uid != "0" {
        user.uid.clone()
    } else {
        format!("anon:{}", user.name)
    }
}

/// Split command head & keyword on the first whitespace or ASCII/fullwidth colon (`:` / `：`).
fn split_command_head(trimmed: &str) -> Option<(&str, &str)> {
    let idx = trimmed.find(|c: char| c.is_whitespace() || c == ':' || c == '：')?;
    let head = trimmed[..idx].trim();
    let rest = trimmed[idx..]
        .trim_start_matches(|c: char| c.is_whitespace() || c == ':' || c == '：')
        .trim();
    if head.is_empty() || rest.is_empty() {
        None
    } else {
        Some((head, rest))
    }
}

/// Parse danmaku text into a structured song / video request command.
pub fn parse_request_command(cfg: &DiangeConfig, raw_text: &str) -> Option<ParsedRequestCommand> {
    parse_request_command_with_privilege(cfg, raw_text, false)
}

/// Parse danmaku text into a structured song / video request command, allowing privileged UIDs even if paused.
pub fn parse_request_command_with_privilege(
    cfg: &DiangeConfig,
    raw_text: &str,
    is_privileged: bool,
) -> Option<ParsedRequestCommand> {
    if !cfg.enabled && !is_privileged {
        return None;
    }
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return None;
    }

    let (head, keyword) = split_command_head(trimmed)?;

    // 1. Explicit video stage command (e.g. `点视频 BV...` or `点视频 鬼畜关键词`, case-insensitive)
    if cfg
        .video_commands
        .split('|')
        .any(|c| c.trim().eq_ignore_ascii_case(head))
    {
        return Some(ParsedRequestCommand {
            sources: vec!["bilibili-video".to_string()],
            keyword: keyword.to_string(),
            requested_mode: PlaybackMode::VideoStage,
            explicit_video_command: true,
        });
    }

    // 2. General song command (e.g. `点歌 夜曲` or `点歌 BV1xxx`, case-insensitive)
    if cfg
        .song_commands
        .split('|')
        .any(|c| c.trim().eq_ignore_ascii_case(head))
    {
        let mut enabled: Vec<(String, u32)> = cfg
            .sources
            .iter()
            .filter(|(_, rule)| rule.enable)
            .map(|(name, rule)| (name.clone(), rule.priority))
            .collect();
        enabled.sort_by_key(|(_, prio)| *prio);
        let sources: Vec<String> = enabled.into_iter().map(|(name, _)| name).collect();
        if sources.is_empty() {
            return None;
        }
        return Some(ParsedRequestCommand {
            sources,
            keyword: keyword.to_string(),
            requested_mode: PlaybackMode::AudioOnly,
            explicit_video_command: false,
        });
    }

    // 3. Per-source shortcut command (case-insensitive: `点w歌`/`点W歌`, `点q歌`/`点Q歌`, `点kg歌`/`点KG歌`, etc.)
    // Explicit per-source commands work even if the source is excluded from general `点歌` fallback (like `kugou-instr`).
    for (source_name, rule) in &cfg.sources {
        if !rule.command.is_empty()
            && rule
                .command
                .split('|')
                .any(|c| c.trim().eq_ignore_ascii_case(head))
        {
            return Some(ParsedRequestCommand {
                sources: vec![source_name.clone()],
                keyword: keyword.to_string(),
                requested_mode: PlaybackMode::AudioOnly,
                explicit_video_command: false,
            });
        }
    }

    None
}

/// Parse viewer cancel / withdraw song request commands (e.g. `取消点歌`, `撤回点歌`, `取消点歌 晴天`, `取消点歌 2`).
/// Returns `Some(None)` for bare command, `Some(Some(arg))` when an optional title/index argument is given.
pub fn parse_cancel_command(cfg: &DiangeConfig, raw_text: &str) -> Option<Option<String>> {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() || cfg.cancel_commands.trim().is_empty() {
        return None;
    }
    let matches_cmd = |head: &str| {
        cfg.cancel_commands
            .split('|')
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .any(|c| c.eq_ignore_ascii_case(head))
    };
    if matches_cmd(trimmed) {
        return Some(None);
    }
    if let Some((head, arg)) = split_command_head(trimmed) {
        if matches_cmd(head) {
            return Some(Some(arg.to_string()));
        }
    }
    None
}

/// Remove a matching queued request for `user`.
/// - Normal viewers can only withdraw their own queued requests (most recent by default, or matching `target_arg`).
/// - Admins / Hosts / Developers can withdraw by 1-based queue index (`1..=len`) or title/requester keyword;
///   with no argument, they withdraw their own most recent queued request to avoid accidental deletion of viewer songs.
pub fn cancel_queued_request(
    queue: &mut Vec<QueueItem>,
    user: &LiveUser,
    is_privileged: bool,
    target_arg: Option<&str>,
) -> Option<QueueItem> {
    let user_key = user_tracking_key(user);
    let can_cancel_others = is_privileged || user.is_admin || user.is_host_or_anchor();
    let arg = target_arg.map(str::trim).filter(|s| !s.is_empty());

    if let Some(query) = arg {
        if can_cancel_others {
            if let Ok(one_based) = query.parse::<usize>() {
                if one_based >= 1 && one_based <= queue.len() {
                    return Some(queue.remove(one_based - 1));
                }
            }
            let q_lower = query.to_lowercase();
            if let Some(pos) = queue.iter().rposition(|item| {
                !item.is_idle
                    && (item.media.title.to_lowercase().contains(&q_lower)
                        || item.requester.name.to_lowercase().contains(&q_lower))
            }) {
                return Some(queue.remove(pos));
            }
            return None;
        }
        let q_lower = query.to_lowercase();
        if let Some(pos) = queue.iter().rposition(|item| {
            !item.is_idle
                && user_tracking_key(&item.requester) == user_key
                && item.media.title.to_lowercase().contains(&q_lower)
        }) {
            return Some(queue.remove(pos));
        }
        return None;
    }

    let pos = queue
        .iter()
        .rposition(|item| !item.is_idle && user_tracking_key(&item.requester) == user_key)?;
    Some(queue.remove(pos))
}

/// Validate viewer permission against DiangeConfig.
pub fn check_permission(cfg: &DiangeConfig, user: &LiveUser) -> Result<(), String> {
    if user.is_host_or_anchor() {
        return Ok(());
    }
    let mut allowed = cfg.allow_everyone;
    if cfg.allow_guard && user.is_guard() {
        allowed = true;
    }
    if cfg.allow_admin && user.is_admin {
        allowed = true;
    }
    let medal_name = cfg.medal_name.trim();
    if !medal_name.is_empty() {
        if user.has_lighted_fan_medal(medal_name, cfg.medal_min_level) {
            allowed = true;
        }
    } else if cfg.medal_min_level > 0 && user.has_lighted_fan_medal("", cfg.medal_min_level) {
        allowed = true;
    }
    if allowed {
        Ok(())
    } else {
        Err("无点歌权限（未满足舰长/房管/粉丝牌等级要求）".into())
    }
}

/// Returns `true` when this request came from a SuperChat meeting the configured priority jump threshold.
pub fn is_qualifying_sc(cfg: &DiangeConfig, sc_price_cny: Option<u64>) -> bool {
    cfg.sc_priority_insert
        && sc_price_cny
            .map(|price| price >= cfg.sc_min_price_cny)
            .unwrap_or(false)
}

/// Validate queue limits, per-user limits, cooldown, and pre-search blacklist.
pub fn check_pre_search_limits(
    cfg: &DiangeConfig,
    user: &LiveUser,
    keyword: &str,
    queue: &[QueueItem],
    blacklist: &[BlacklistEntry],
    cooldowns: &HashMap<String, i64>,
    now_secs: i64,
) -> Result<(), String> {
    check_pre_search_limits_with_sc(
        cfg,
        user,
        keyword,
        queue,
        blacklist,
        cooldowns,
        now_secs,
        false,
    )
}

/// Validate pre-search limits; qualifying SCs with `sc_bypass_limits` still respect blacklists
/// while bypassing soft queue caps, per-user limits, and cooldowns.
#[allow(clippy::too_many_arguments)]
pub fn check_pre_search_limits_with_sc(
    cfg: &DiangeConfig,
    user: &LiveUser,
    keyword: &str,
    queue: &[QueueItem],
    blacklist: &[BlacklistEntry],
    cooldowns: &HashMap<String, i64>,
    now_secs: i64,
    bypass_soft_limits: bool,
) -> Result<(), String> {
    check_pre_search_limits_with_in_flight(
        cfg,
        user,
        keyword,
        queue,
        blacklist,
        cooldowns,
        now_secs,
        bypass_soft_limits,
        0,
        0,
    )
}

/// Validate pre-search limits including currently in-flight concurrent searches so spam bursts
/// cannot bypass `queue_max`, `user_max`, or `cooldown_secs`.
#[allow(clippy::too_many_arguments)]
pub fn check_pre_search_limits_with_in_flight(
    cfg: &DiangeConfig,
    user: &LiveUser,
    keyword: &str,
    queue: &[QueueItem],
    blacklist: &[BlacklistEntry],
    cooldowns: &HashMap<String, i64>,
    now_secs: i64,
    bypass_soft_limits: bool,
    in_flight_total: usize,
    in_flight_for_user: usize,
) -> Result<(), String> {
    // User UID blacklist (always enforced)
    if is_user_blacklisted(blacklist, &user.uid) {
        return Err(format!("用户 {} 在点歌黑名单中", user.name));
    }

    // Keyword blacklist (always enforced)
    if let Some(reason) = match_keyword_blacklist(blacklist, keyword) {
        return Err(format!("点歌关键词命中黑名单: {reason}"));
    }

    if bypass_soft_limits {
        return Ok(());
    }

    if queue.len().saturating_add(in_flight_total) >= cfg.queue_max {
        return Err(format!("点歌队列已满（上限 {} 首）", cfg.queue_max));
    }

    let user_key = user_tracking_key(user);

    if cfg.user_max > 0 && !user.is_admin && !user.is_host_or_anchor() {
        let count = queue
            .iter()
            .filter(|q| !q.is_idle && user_tracking_key(&q.requester) == user_key)
            .count()
            .saturating_add(in_flight_for_user);
        if count >= cfg.user_max {
            return Err(format!("{} 队列中已有 {} 首，达到单人上限", user.name, count));
        }
    }

    if cfg.cooldown_secs > 0 && !user.is_admin && !user.is_host_or_anchor() {
        if let Some(&last_ts) = cooldowns.get(&user_key) {
            let elapsed = now_secs - last_ts;
            if elapsed < cfg.cooldown_secs as i64 {
                let remain = cfg.cooldown_secs as i64 - elapsed;
                return Err(format!("{} 点歌冷却中（剩余 {}s）", user.name, remain));
            }
        }
    }

    Ok(())
}

/// Post-search validation: title/BV blacklist, dedupe (optionally allowing SC to promote an already-queued item),
/// and max duration guard.
pub fn check_post_search_rules(
    cfg: &DiangeConfig,
    media: &MediaInfo,
    mode: PlaybackMode,
    queue: &[QueueItem],
    now_playing_id: Option<&str>,
    blacklist: &[BlacklistEntry],
) -> Result<(), String> {
    check_post_search_rules_with_sc(cfg, media, mode, queue, now_playing_id, blacklist, None)
}

pub fn check_post_search_rules_with_sc(
    cfg: &DiangeConfig,
    media: &MediaInfo,
    mode: PlaybackMode,
    queue: &[QueueItem],
    now_playing_id: Option<&str>,
    blacklist: &[BlacklistEntry],
    qualifying_sc_price: Option<u64>,
) -> Result<(), String> {
    if let Some(reason) = match_media_blacklist(blacklist, media) {
        return Err(format!("曲目命中黑名单: {reason}"));
    }

    if cfg.dedupe_in_queue {
        let target_id = media.meta.id();
        if now_playing_id == Some(target_id.as_str()) {
            return Err(format!("《{}》正在播放中", media.title));
        }
        if let Some(existing) = queue.iter().find(|q| q.media.meta.id() == target_id) {
            let can_sc_promote = qualifying_sc_price
                .map(|price| {
                    existing.priority < RequestPriority::Gift
                        || (existing.priority == RequestPriority::Gift
                            && cfg.sc_sort_by_price
                            && price > existing.sc_price_cny.unwrap_or(0))
                })
                .unwrap_or(false);
            if !can_sc_promote {
                return Err(format!("《{}》已在播放或队列中", media.title));
            }
        }
    }

    if let Some(dur) = media.duration_secs {
        let max_dur = match mode {
            PlaybackMode::VideoStage => cfg.max_video_duration_secs,
            PlaybackMode::AudioOnly => cfg.max_audio_duration_secs,
        };
        if max_dur > 0 && dur > max_dur {
            return Err(format!(
                "《{}》时长 {}s 超过上限 {}s",
                media.title, dur, max_dur
            ));
        }
    }

    Ok(())
}

pub fn compute_priority(cfg: &DiangeConfig, user: &LiveUser) -> RequestPriority {
    compute_priority_full(cfg, user, false, None)
}

pub fn compute_priority_with_privilege(
    cfg: &DiangeConfig,
    user: &LiveUser,
    is_privileged: bool,
) -> RequestPriority {
    compute_priority_full(cfg, user, is_privileged, None)
}

pub fn compute_priority_full(
    cfg: &DiangeConfig,
    user: &LiveUser,
    is_privileged: bool,
    sc_price_cny: Option<u64>,
) -> RequestPriority {
    // 1. 开发者 (disclosed privileged UID when enabled)
    if is_privileged {
        return RequestPriority::Developer;
    }
    // 2. 主播 (desktop host or live room owner)
    if user.is_host_or_anchor() {
        return RequestPriority::Host;
    }
    // 3. SC 醒目留言付费插队
    if is_qualifying_sc(cfg, sc_price_cny) {
        return RequestPriority::Gift;
    }
    // When identity tier priority insert is disabled, all non-SC viewer requests stay FIFO
    if !cfg.guard_priority_insert {
        return RequestPriority::Normal;
    }
    // 4. 房管
    if user.is_admin {
        return RequestPriority::Admin;
    }
    // 5. 总督 > 6. 提督 > 7. 舰长 (Bilibili guard_level: 1=总督, 2=提督, 3=舰长)
    match user.guard_level {
        1 => return RequestPriority::Governor,
        2 => return RequestPriority::Admiral,
        3 => return RequestPriority::Captain,
        _ => {}
    }
    // 8. 粉丝团灯牌粉丝（本直播间已点亮粉丝牌，或匹配主播配置的粉丝牌）
    if user.has_lighted_fan_medal(&cfg.medal_name, cfg.medal_min_level) {
        return RequestPriority::Medal;
    }
    // 9. 无粉丝牌用户
    RequestPriority::Normal
}

/// Insert a queue item preserving full tiered priority bands:
/// `Developer > Host > Gift(SC) > Admin > Governor > Admiral > Captain > Medal > Normal`.
/// Within the `Gift(SC)` band, higher SC amounts jump ahead of lower SC amounts when `sc_sort_by_price` is true;
/// equal priority & equal SC amount stay strictly FIFO.
pub fn insert_with_priority(queue: &mut Vec<QueueItem>, item: QueueItem) -> usize {
    insert_with_priority_and_sc(queue, item, true)
}

pub fn insert_with_priority_and_sc(
    queue: &mut Vec<QueueItem>,
    item: QueueItem,
    sc_sort_by_price: bool,
) -> usize {
    if item.priority == RequestPriority::Normal {
        queue.push(item);
        return queue.len() - 1;
    }
    let item_price = item.sc_price_cny.unwrap_or(0);
    let pos = queue
        .iter()
        .position(|existing| {
            if existing.priority < item.priority {
                true
            } else if existing.priority == item.priority
                && item.priority == RequestPriority::Gift
                && sc_sort_by_price
            {
                existing.sc_price_cny.unwrap_or(0) < item_price
            } else {
                false
            }
        })
        .unwrap_or(queue.len());
    queue.insert(pos, item);
    pos
}

fn is_user_blacklisted(blacklist: &[BlacklistEntry], uid: &str) -> bool {
    let target = uid.trim();
    if target.is_empty() {
        return false;
    }
    blacklist
        .iter()
        .any(|b| b.kind == BlacklistKind::UserUid && !b.value.trim().is_empty() && b.value.trim() == target)
}

fn match_keyword_blacklist(blacklist: &[BlacklistEntry], keyword: &str) -> Option<String> {
    let kw_lower = keyword.to_lowercase();
    for b in blacklist {
        if b.kind == BlacklistKind::Keyword || b.kind == BlacklistKind::Bvid {
            let val_trimmed = b.value.trim();
            if val_trimmed.is_empty() {
                continue;
            }
            let val_lower = val_trimmed.to_lowercase();
            let hit = if b.exact {
                kw_lower == val_lower
            } else {
                kw_lower.contains(&val_lower)
            };
            if hit {
                return Some(if b.reason.is_empty() {
                    b.value.clone()
                } else {
                    b.reason.clone()
                });
            }
        }
    }
    None
}

fn match_media_blacklist(blacklist: &[BlacklistEntry], media: &MediaInfo) -> Option<String> {
    let title_lower = media.title.to_lowercase();
    let id_lower = media.meta.identifier.to_lowercase();
    for b in blacklist {
        let val_trimmed = b.value.trim();
        if val_trimmed.is_empty() {
            continue;
        }
        let val_lower = val_trimmed.to_lowercase();
        let hit = match b.kind {
            BlacklistKind::Title | BlacklistKind::Keyword => {
                if b.exact {
                    title_lower == val_lower
                } else {
                    title_lower.contains(&val_lower)
                }
            }
            BlacklistKind::Bvid => id_lower.contains(&val_lower),
            BlacklistKind::UserUid => false,
        };
        if hit {
            return Some(if b.reason.is_empty() {
                b.value.clone()
            } else {
                b.reason.clone()
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use firefly_miaosic::{MediaKind, MediaMeta, Picture};

    #[test]
    fn parses_song_video_and_source_commands() {
        let cfg = DiangeConfig::default();

        let r1 = parse_request_command(&cfg, "点歌 夜曲").unwrap();
        assert_eq!(r1.keyword, "夜曲");
        assert_eq!(r1.requested_mode, PlaybackMode::AudioOnly);
        assert_eq!(r1.sources[0], "netease");

        let r2 = parse_request_command(&cfg, "点视频 BV1GJ411x7h7").unwrap();
        assert_eq!(r2.requested_mode, PlaybackMode::VideoStage);
        assert!(r2.explicit_video_command);
        assert_eq!(r2.sources, vec!["bilibili-video"]);

        let r3 = parse_request_command(&cfg, "点q歌 晴天").unwrap();
        assert_eq!(r3.sources, vec!["qq"]);
        assert_eq!(r3.keyword, "晴天");

        // Colon separators (fullwidth & ASCII)
        let r4 = parse_request_command(&cfg, "点歌：稻香").unwrap();
        assert_eq!(r4.keyword, "稻香");
        let r5 = parse_request_command(&cfg, "点视频:BV1GJ411x7h7").unwrap();
        assert_eq!(r5.keyword, "BV1GJ411x7h7");
        assert!(r5.explicit_video_command);

        // Case-insensitive shortcut commands (`点W歌` == `点w歌`, `点KG歌` == `点kg歌`, `点AU歌` == `点au歌`)
        let r6 = parse_request_command(&cfg, "点W歌 夜曲").unwrap();
        assert_eq!(r6.sources, vec!["netease"]);
        let r7 = parse_request_command(&cfg, "点Q歌 晴天").unwrap();
        assert_eq!(r7.sources, vec!["qq"]);
        let r8 = parse_request_command(&cfg, "点KG歌 孤勇者").unwrap();
        assert_eq!(r8.sources, vec!["kugou"]);
        let r9 = parse_request_command(&cfg, "点AU歌 威风堂堂").unwrap();
        assert_eq!(r9.sources, vec!["bilibili"]);
    }

    #[test]
    fn masked_zero_uid_users_do_not_collide_on_cooldown() {
        let mut cfg = DiangeConfig::default();
        cfg.cooldown_secs = 60;
        let u_a = LiveUser {
            uid: "0".into(),
            name: "张***".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: None,
        };
        let u_b = LiveUser {
            uid: "0".into(),
            name: "李***".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: None,
        };
        let mut cooldowns = HashMap::new();
        cooldowns.insert(user_tracking_key(&u_a), 1000);
        // Same masked user is still in cooldown
        assert!(check_pre_search_limits(&cfg, &u_a, "夜曲", &[], &[], &cooldowns, 1010).is_err());
        // Different masked user is NOT blocked by u_a's cooldown
        assert!(check_pre_search_limits(&cfg, &u_b, "晴天", &[], &[], &cooldowns, 1010).is_ok());
    }

    #[test]
    fn guard_priority_inserts_ahead_of_normal_requests() {
        let mut queue = Vec::new();
        let make_item = |title: &str, prio: RequestPriority| {
            QueueItem::new(
                MediaInfo {
                    title: title.into(),
                    artist: "A".into(),
                    artists: vec!["A".into()],
                    album: String::new(),
                    cover: Picture::default(),
                    duration_secs: Some(180),
                    media_kind: MediaKind::Audio,
                    meta: MediaMeta::new("netease", title),
                },
                LiveUser::system(),
                PlaybackMode::AudioOnly,
                prio,
                false,
            )
        };

        insert_with_priority(&mut queue, make_item("normal1", RequestPriority::Normal));
        insert_with_priority(&mut queue, make_item("normal2", RequestPriority::Normal));
        insert_with_priority(&mut queue, make_item("guard1", RequestPriority::Captain));
        insert_with_priority(&mut queue, make_item("guard2", RequestPriority::Captain));

        let titles: Vec<&str> = queue.iter().map(|i| i.media.title.as_str()).collect();
        assert_eq!(titles, vec!["guard1", "guard2", "normal1", "normal2"]);
    }

    #[test]
    fn sc_priority_jumps_ahead_of_guard_and_sorts_by_price_fifo_on_ties() {
        let cfg = DiangeConfig::default();
        let normal_user = LiveUser {
            uid: "100".into(),
            name: "普通观众".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: None,
        };
        assert_eq!(
            compute_priority_full(&cfg, &normal_user, false, Some(29)),
            RequestPriority::Normal
        );
        assert_eq!(
            compute_priority_full(&cfg, &normal_user, false, Some(30)),
            RequestPriority::Gift
        );

        let make = |title: &str, prio: RequestPriority, sc: Option<u64>| {
            let mut q = QueueItem::new(
                MediaInfo {
                    title: title.into(),
                    artist: "A".into(),
                    artists: vec!["A".into()],
                    album: String::new(),
                    cover: Picture::default(),
                    duration_secs: Some(180),
                    media_kind: MediaKind::Audio,
                    meta: MediaMeta::new("netease", title),
                },
                normal_user.clone(),
                PlaybackMode::AudioOnly,
                prio,
                false,
            );
            q.sc_price_cny = sc;
            q
        };

        let mut queue = Vec::new();
        insert_with_priority_and_sc(&mut queue, make("normal", RequestPriority::Normal, None), true);
        insert_with_priority_and_sc(&mut queue, make("guard", RequestPriority::Captain, None), true);
        insert_with_priority_and_sc(&mut queue, make("sc30_a", RequestPriority::Gift, Some(30)), true);
        insert_with_priority_and_sc(&mut queue, make("sc100", RequestPriority::Gift, Some(100)), true);
        insert_with_priority_and_sc(&mut queue, make("sc30_b", RequestPriority::Gift, Some(30)), true);
        insert_with_priority_and_sc(&mut queue, make("host", RequestPriority::Host, None), true);

        let titles: Vec<&str> = queue.iter().map(|i| i.media.title.as_str()).collect();
        assert_eq!(titles, vec!["host", "sc100", "sc30_a", "sc30_b", "guard", "normal"]);
    }

    #[test]
    fn full_eight_tier_priority_hierarchy_and_legacy_guard_alias() {
        use firefly_liveroom::FanMedal;

        // Legacy persisted `"guard"` JSON must deserialize seamlessly as `Captain`
        let legacy: RequestPriority = serde_json::from_str("\"guard\"").unwrap();
        assert_eq!(legacy, RequestPriority::Captain);

        let cfg = DiangeConfig::default();

        let dev_user = LiveUser {
            uid: "8628183".into(),
            name: "开发者".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: None,
        };
        let anchor_user = LiveUser {
            uid: "10".into(),
            name: "主播".into(),
            is_anchor: true,
            is_admin: true,
            guard_level: 0,
            medal: None,
        };
        let admin_user = LiveUser {
            uid: "11".into(),
            name: "房管".into(),
            is_anchor: false,
            is_admin: true,
            guard_level: 3, // Even if also a captain, Admin tier wins
            medal: Some(FanMedal::current_room("萤火", 20)),
        };
        let gov_user = LiveUser {
            uid: "12".into(),
            name: "总督".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 1,
            medal: Some(FanMedal::current_room("萤火", 25)),
        };
        let adm_user = LiveUser {
            uid: "13".into(),
            name: "提督".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 2,
            medal: Some(FanMedal::current_room("萤火", 18)),
        };
        let cap_user = LiveUser {
            uid: "14".into(),
            name: "舰长".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 3,
            medal: Some(FanMedal::current_room("萤火", 12)),
        };
        let medal_user = LiveUser {
            uid: "15".into(),
            name: "灯牌粉".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: Some(FanMedal::current_room("萤火", 6)),
        };
        let grey_medal_user = LiveUser {
            uid: "16".into(),
            name: "灰牌粉".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: Some(FanMedal {
                name: "萤火".into(),
                level: 10,
                is_lighted: false,
                is_current_room: true,
                room_id: Some(100),
                anchor_uid: Some(10),
            }),
        };
        let other_room_medal_user = LiveUser {
            uid: "17".into(),
            name: "别家粉".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: Some(FanMedal {
                name: "别家牌".into(),
                level: 25,
                is_lighted: true,
                is_current_room: false,
                room_id: Some(999),
                anchor_uid: Some(999),
            }),
        };
        let normal_user = LiveUser {
            uid: "18".into(),
            name: "无牌观众".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: None,
        };

        assert_eq!(compute_priority_full(&cfg, &dev_user, true, None), RequestPriority::Developer);
        assert_eq!(compute_priority_full(&cfg, &anchor_user, false, None), RequestPriority::Host);
        assert_eq!(compute_priority_full(&cfg, &admin_user, false, None), RequestPriority::Admin);
        assert_eq!(compute_priority_full(&cfg, &gov_user, false, None), RequestPriority::Governor);
        assert_eq!(compute_priority_full(&cfg, &adm_user, false, None), RequestPriority::Admiral);
        assert_eq!(compute_priority_full(&cfg, &cap_user, false, None), RequestPriority::Captain);
        assert_eq!(compute_priority_full(&cfg, &medal_user, false, None), RequestPriority::Medal);
        assert_eq!(compute_priority_full(&cfg, &grey_medal_user, false, None), RequestPriority::Normal);
        assert_eq!(compute_priority_full(&cfg, &other_room_medal_user, false, None), RequestPriority::Normal);
        assert_eq!(compute_priority_full(&cfg, &normal_user, false, None), RequestPriority::Normal);

        // Insert in reverse order (lowest -> highest) and verify strict ordering + FIFO on ties
        let make_for = |title: &str, user: &LiveUser, priv_flag: bool, sc: Option<u64>| {
            let prio = compute_priority_full(&cfg, user, priv_flag, sc);
            let mut q = QueueItem::new(
                MediaInfo {
                    title: title.into(),
                    artist: "A".into(),
                    artists: vec!["A".into()],
                    album: String::new(),
                    cover: Picture::default(),
                    duration_secs: Some(180),
                    media_kind: MediaKind::Audio,
                    meta: MediaMeta::new("netease", title),
                },
                user.clone(),
                PlaybackMode::AudioOnly,
                prio,
                false,
            );
            q.sc_price_cny = sc;
            q
        };

        let mut queue = Vec::new();
        insert_with_priority_and_sc(&mut queue, make_for("无牌1", &normal_user, false, None), true);
        insert_with_priority_and_sc(&mut queue, make_for("灰牌", &grey_medal_user, false, None), true);
        insert_with_priority_and_sc(&mut queue, make_for("别家牌", &other_room_medal_user, false, None), true);
        insert_with_priority_and_sc(&mut queue, make_for("灯牌1", &medal_user, false, None), true);
        insert_with_priority_and_sc(&mut queue, make_for("灯牌2", &medal_user, false, None), true);
        insert_with_priority_and_sc(&mut queue, make_for("舰长", &cap_user, false, None), true);
        insert_with_priority_and_sc(&mut queue, make_for("提督", &adm_user, false, None), true);
        insert_with_priority_and_sc(&mut queue, make_for("总督", &gov_user, false, None), true);
        insert_with_priority_and_sc(&mut queue, make_for("房管", &admin_user, false, None), true);
        insert_with_priority_and_sc(&mut queue, make_for("SC50", &normal_user, false, Some(50)), true);
        insert_with_priority_and_sc(&mut queue, make_for("主播", &anchor_user, false, None), true);
        insert_with_priority_and_sc(&mut queue, make_for("开发者", &dev_user, true, None), true);

        let titles: Vec<&str> = queue.iter().map(|i| i.media.title.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "开发者", "主播", "SC50", "房管", "总督", "提督", "舰长", "灯牌1", "灯牌2",
                "无牌1", "灰牌", "别家牌"
            ]
        );
    }

    #[test]
    fn cancel_command_withdraws_own_request_and_respects_permissions() {
        let cfg = DiangeConfig::default();
        assert_eq!(parse_cancel_command(&cfg, "取消点歌"), Some(None));
        assert_eq!(parse_cancel_command(&cfg, "撤回点歌"), Some(None));
        assert_eq!(
            parse_cancel_command(&cfg, "取消点歌 晴天"),
            Some(Some("晴天".into()))
        );
        assert_eq!(
            parse_cancel_command(&cfg, "撤回点歌：2"),
            Some(Some("2".into()))
        );
        assert_eq!(parse_cancel_command(&cfg, "点歌 晴天"), None);

        let viewer_a = LiveUser {
            uid: "101".into(),
            name: "观众A".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: None,
        };
        let viewer_b = LiveUser {
            uid: "102".into(),
            name: "观众B".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: None,
        };
        let admin = LiveUser {
            uid: "201".into(),
            name: "房管".into(),
            is_anchor: false,
            is_admin: true,
            guard_level: 0,
            medal: None,
        };

        let make = |title: &str, u: &LiveUser| {
            QueueItem::new(
                MediaInfo {
                    title: title.into(),
                    artist: "X".into(),
                    artists: vec!["X".into()],
                    album: String::new(),
                    cover: Picture::default(),
                    duration_secs: Some(180),
                    media_kind: MediaKind::Audio,
                    meta: MediaMeta::new("netease", title),
                },
                u.clone(),
                PlaybackMode::AudioOnly,
                RequestPriority::Normal,
                false,
            )
        };

        let mut q = vec![
            make("夜曲", &viewer_a),
            make("晴天", &viewer_b),
            make("稻香", &viewer_a),
        ];

        // Viewer A cannot cancel Viewer B's song
        assert!(cancel_queued_request(&mut q, &viewer_a, false, Some("晴天")).is_none());
        // Viewer A bare cancel withdraws their latest ("稻香"), keeping "夜曲"
        let removed = cancel_queued_request(&mut q, &viewer_a, false, None).unwrap();
        assert_eq!(removed.media.title, "稻香");
        // Admin can cancel by 1-based queue index (#2 = "晴天")
        let removed_by_admin = cancel_queued_request(&mut q, &admin, false, Some("2")).unwrap();
        assert_eq!(removed_by_admin.media.title, "晴天");
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].media.title, "夜曲");
    }

    #[test]
    fn empty_blacklist_entry_is_ignored_and_unlighted_medal_rejected() {
        let mut cfg = DiangeConfig::default();
        cfg.allow_everyone = false;
        cfg.medal_name = " 萤火牌 ".into();
        cfg.medal_min_level = 5;

        let unlighted_user = LiveUser {
            uid: "777".into(),
            name: "灰牌观众".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: Some(firefly_liveroom::FanMedal {
                name: "萤火牌".into(),
                level: 10,
                is_lighted: false,
                is_current_room: true,
                room_id: None,
                anchor_uid: None,
            }),
        };
        assert!(
            check_permission(&cfg, &unlighted_user).is_err(),
            "unlighted fan medal must NOT satisfy medal_name permission"
        );

        let lighted_user = LiveUser {
            medal: Some(firefly_liveroom::FanMedal {
                name: "萤火牌".into(),
                level: 5,
                is_lighted: true,
                is_current_room: true,
                room_id: None,
                anchor_uid: None,
            }),
            ..unlighted_user.clone()
        };
        assert!(check_permission(&cfg, &lighted_user).is_ok());

        // Blank blacklist entry must never block normal requests
        let blank_bl = vec![BlacklistEntry::new(
            BlacklistKind::Keyword,
            "   ",
            false,
            "空规则",
        )];
        assert!(
            check_pre_search_limits(&cfg, &lighted_user, "夜曲", &[], &blank_bl, &HashMap::new(), 100)
                .is_ok()
        );
    }
}
