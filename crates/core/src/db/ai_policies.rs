//! AI 操作の自動承認ポリシー。
//!
//! MCP は env `LIGROL_AI_AUTO_APPROVE` を読み、対象 action をここへ upsert する。
//! アプリは承認ダイアログを出す前にこのポリシーと直近 1 時間の自動承認件数を見る。
//!
//! このテーブルは **device-local**（Drive バックアップ対象外）。owner_id 込みなので、
//! アカウントを切り替えても他 owner のポリシーは効かない。

use sqlx::sqlite::SqlitePool;

/// 自動承認の対象になる action（`ai_jobs.action` と同じ値）。
pub const ACTIONS: &[&str] = &["download", "open_book", "ocr", "epub_extract"];

/// 1 時間あたりの自動承認上限。超えたら手動ダイアログに戻す。
///
/// 悪用対策ではなく、AI のループ・誤解で大量に実行する事故のブレーキ。
pub fn limit_per_hour(action: &str) -> Option<u32> {
    match action {
        "download" => Some(200),
        "open_book" => Some(300),
        "ocr" => Some(5),
        "epub_extract" => Some(20),
        _ => None,
    }
}

/// `LIGROL_AI_AUTO_APPROVE` の値を action 一覧へ解釈する。
///
/// - 空 / 未設定: なし
/// - `all`: 全部
/// - カンマ区切り: 既知の action だけ採用（未知は無視）
pub fn parse_actions(value: &str) -> Vec<&'static str> {
    let mut actions = Vec::new();
    for token in value.split(',') {
        let token = token.trim().to_ascii_lowercase();
        if token.is_empty() {
            continue;
        }
        if token == "all" {
            for action in ACTIONS {
                if !actions.contains(action) {
                    actions.push(*action);
                }
            }
            continue;
        }
        if let Some(action) = ACTIONS.iter().find(|action| **action == token)
            && !actions.contains(action)
        {
            actions.push(*action);
        }
    }
    actions
}

/// 自動承認してよいか（ポリシー有効 + 上限内）。
pub fn should_auto_approve(action: &str, enabled: bool, auto_last_hour: u32) -> bool {
    enabled
        && limit_per_hour(action)
            .is_some_and(|limit| auto_last_hour < limit)
}

/// MCP 起動時: env の内容をこのクライアントの action 群へ同期する。
///
/// env から外した action は `enabled = 0` になる（MCP 再起動で無効化）。
pub fn sync_from_env(
    pool: &SqlitePool,
    owner_id: &str,
    client_id: &str,
    value: Option<&str>,
) -> Result<(), sqlx::Error> {
    let enabled = parse_actions(value.unwrap_or_default());
    crate::db::block_on(async {
        for action in ACTIONS {
            sqlx::query(
                "INSERT INTO ai_approval_policies \
                 (owner_id, client_id, action, enabled, source, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, 'env', CURRENT_TIMESTAMP) \
                 ON CONFLICT(owner_id, client_id, action) DO UPDATE SET \
                 enabled = excluded.enabled, source = 'env', updated_at = CURRENT_TIMESTAMP",
            )
            .bind(owner_id)
            .bind(client_id)
            .bind(action)
            .bind(i64::from(enabled.contains(action)))
            .execute(pool)
            .await?;
        }
        Ok(())
    })
}

/// このクライアントの action が自動承認になっているか。
pub fn is_enabled(
    pool: &SqlitePool,
    owner_id: &str,
    client_id: &str,
    action: &str,
) -> Result<bool, sqlx::Error> {
    crate::db::block_on(async {
        let enabled: Option<i64> = sqlx::query_scalar(
            "SELECT enabled FROM ai_approval_policies \
             WHERE owner_id = ?1 AND client_id = ?2 AND action = ?3",
        )
        .bind(owner_id)
        .bind(client_id)
        .bind(action)
        .fetch_optional(pool)
        .await?;
        Ok(enabled.unwrap_or(0) != 0)
    })
}

/// 直近 1 時間に自動承認された件数（上限判定用）。
pub fn count_auto_last_hour(
    pool: &SqlitePool,
    owner_id: &str,
    client_id: &str,
    action: &str,
) -> Result<u32, sqlx::Error> {
    crate::db::block_on(async {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM ai_jobs \
             WHERE owner_id = ?1 AND client_id = ?2 AND action = ?3 \
               AND approval = 'auto' AND created_at >= datetime('now', '-1 hour')",
        )
        .bind(owner_id)
        .bind(client_id)
        .bind(action)
        .fetch_one(pool)
        .await?;
        Ok(count.max(0) as u32)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_parsing_accepts_all_and_known_actions_only() {
        assert_eq!(parse_actions(""), Vec::<&str>::new());
        assert_eq!(parse_actions("all"), ACTIONS);
        assert_eq!(
            parse_actions(" download , open_book "),
            vec!["download", "open_book"]
        );
        assert_eq!(
            parse_actions("download,unknown,download"),
            vec!["download"]
        );
        assert_eq!(parse_actions("ALL"), ACTIONS);
    }

    #[test]
    fn limits_match_the_agreed_numbers() {
        assert_eq!(limit_per_hour("download"), Some(200));
        assert_eq!(limit_per_hour("open_book"), Some(300));
        assert_eq!(limit_per_hour("ocr"), Some(5));
        assert_eq!(limit_per_hour("epub_extract"), Some(20));
        assert_eq!(limit_per_hour("unknown"), None);
    }

    #[test]
    fn auto_approval_stops_at_the_limit() {
        assert!(!should_auto_approve("download", false, 0));
        assert!(should_auto_approve("download", true, 199));
        assert!(!should_auto_approve("download", true, 200));
        assert!(should_auto_approve("open_book", true, 299));
        assert!(!should_auto_approve("open_book", true, 300));
        assert!(!should_auto_approve("ocr", true, 5));
        assert!(!should_auto_approve("unknown", true, 0));
    }

    #[test]
    fn sync_writes_and_disables_per_client() {
        let pool = crate::db::test_pool();
        sync_from_env(&pool, "owner", "client", Some("download,open_book")).unwrap();
        assert!(is_enabled(&pool, "owner", "client", "download").unwrap());
        assert!(is_enabled(&pool, "owner", "client", "open_book").unwrap());
        assert!(!is_enabled(&pool, "owner", "client", "ocr").unwrap());
        // 別クライアントには影響しない
        assert!(!is_enabled(&pool, "owner", "other", "download").unwrap());

        sync_from_env(&pool, "owner", "client", None).unwrap();
        assert!(!is_enabled(&pool, "owner", "client", "download").unwrap());
        assert!(!is_enabled(&pool, "owner", "client", "open_book").unwrap());
    }

    #[test]
    fn auto_count_is_per_action_and_last_hour() {
        let pool = crate::db::test_pool();
        crate::db::block_on(async {
            let rows: [&'static str; 5] = [
                "INSERT INTO ai_jobs (id, client_id, action, target, params_json, \
                     params_hash, status, owner_id, approval, created_at) \
                     VALUES ('1', 'client', 'download', 't', '{}', 'h', 'succeeded', \
                     'owner', 'auto', datetime('now'))",
                "INSERT INTO ai_jobs (id, client_id, action, target, params_json, \
                     params_hash, status, owner_id, approval, created_at) \
                     VALUES ('2', 'client', 'download', 't', '{}', 'h', 'succeeded', \
                     'owner', 'auto', datetime('now', '-10 minutes'))",
                "INSERT INTO ai_jobs (id, client_id, action, target, params_json, \
                     params_hash, status, owner_id, approval, created_at) \
                     VALUES ('3', 'client', 'download', 't', '{}', 'h', 'succeeded', \
                     'owner', 'auto', datetime('now', '-2 hours'))",
                "INSERT INTO ai_jobs (id, client_id, action, target, params_json, \
                     params_hash, status, owner_id, approval, created_at) \
                     VALUES ('4', 'client', 'download', 't', '{}', 'h', 'succeeded', \
                     'owner', 'manual', datetime('now'))",
                "INSERT INTO ai_jobs (id, client_id, action, target, params_json, \
                     params_hash, status, owner_id, approval, created_at) \
                     VALUES ('5', 'client', 'open_book', 't', '{}', 'h', 'succeeded', \
                     'owner', 'auto', datetime('now'))",
            ];
            for sql in rows {
                sqlx::query(sql).execute(&pool).await.unwrap();
            }
        });
        assert_eq!(
            count_auto_last_hour(&pool, "owner", "client", "download").unwrap(),
            2
        );
        assert_eq!(
            count_auto_last_hour(&pool, "owner", "client", "open_book").unwrap(),
            1
        );
        assert_eq!(
            count_auto_last_hour(&pool, "owner", "client", "ocr").unwrap(),
            0
        );
    }
}
