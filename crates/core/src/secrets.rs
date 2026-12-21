//! OS keyring-backed secret storage (sessions, OAuth tokens). Passwords are
//! never stored — only session cookies / tokens.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

#[cfg(target_os = "macos")]
mod shared;
#[cfg(target_os = "macos")]
use shared::DataProtectionKeychain;

/// テスト用スイッチ: keychain に触れず、プロセス内メモリだけで完結させる。
///
/// テストは `BookshelfView::new` → 所有者フィルタ → `db_key()` の経路で
/// keychain に到達してしまう。開発機では許可ダイアログが出て（応答するまで
/// ブロックするためテストが数分止まる）、CI のランナーでは取得できない
/// アイテムの作成が走る。テストからは `use_memory_backend()` を呼んで
/// keychain を触らせない。
static MEMORY_ONLY: AtomicBool = AtomicBool::new(false);

/// プロセス内キャッシュ（`service:user` → secret）。
///
/// keychain の読み出しは OS の許可ダイアログを伴い得る。とくに開発ビルドは
/// 再ビルドのたびにバイナリの署名が変わり、アイテムの ACL が無効化されるため
/// 毎回確認される。`db_key()` のように本棚・履歴・ノートの表示経路から何度も
/// 読まれる値ではダイアログが連続してしまうので、プロセス内で 1 度読んだら
/// 使い回す（`save` / `delete` ではキャッシュも更新する）。
fn cache() -> &'static Mutex<HashMap<String, Option<String>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cache_key(service: &str, user: &str) -> String {
    format!("{service}:{user}")
}

fn cache_get(key: &str) -> Option<Option<String>> {
    let guard = cache().lock().unwrap_or_else(|e| e.into_inner());
    guard.get(key).cloned()
}

fn cache_put(key: String, value: Option<String>) {
    cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, value);
}

fn cache_remove(key: &str) {
    cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(key);
}

pub const SERVICE: &str = "com.megablacklabel.ligrol";

/// macOS の data protection keychain で、アプリ本体と `ligrol-mcp` が共有するグループ。
///
/// Developer ID の provisioning profile は `98246DV5S4.*`（Team ID 接頭辞付き）を
/// ワイルドカードで許可するため、portal 側で capability を有効化する必要はない。
/// 署名時に `keychain-access-groups` entitlement で同じ名前を書くこと。
pub const KEYCHAIN_GROUP: &str = "98246DV5S4.com.megablacklabel.ligrol.shared";

/// MCP が読むスロットか（data protection keychain に置く対象）。
///
/// MCP が必要とするのは DB 鍵（`owner_sub` と本文の復号）、所有者判定用の
/// Google プロフィール（`google-profile`）、pack ルート鍵（表紙の復号）。
/// セッション鍵などアプリ専用のものは file-based keyring に残す。
pub fn is_shared_slot(user: &str) -> bool {
    user == USER_DB_KEY || user == USER_GOOGLE_PROFILE || user.starts_with(PACK_ROOT_KEY_PREFIX)
}

/// 共有スロットの保存先（macOS の data protection keychain）。テストで差し替える。
pub(crate) trait SharedKeychain: Send + Sync {
    fn load(&self, user: &str) -> Result<Option<String>, SecretError>;
    fn save(&self, user: &str, secret: &str) -> Result<(), SecretError>;
    fn delete(&self, user: &str) -> Result<(), SecretError>;
}

#[cfg(target_os = "macos")]
fn platform_shared_keychain() -> Option<Arc<dyn SharedKeychain>> {
    Some(Arc::new(DataProtectionKeychain))
}

#[cfg(not(target_os = "macos"))]
fn platform_shared_keychain() -> Option<Arc<dyn SharedKeychain>> {
    None
}
pub const USER_TECHBOOKFEST: &str = "techbookfest";
pub const USER_GOOGLE: &str = "google";
/// 取得済み Google プロフィール（`sub` 等）の保存キー。
///
/// `sub` は `books.owner_sub` の判定（バックアップの所有者フィルタ・本棚の絞り込み）に
/// 使うため、起動直後にネットワーク取得できない場合でも復元できるよう残す。
pub const USER_GOOGLE_PROFILE: &str = "google-profile";
/// BOOTH（booth.pm）のセッション Cookie の保存キー。
pub const USER_BOOTH: &str = "booth";
/// `books.owner_sub` 暗号化用のローカル鍵（keyring）。
pub const USER_DB_KEY: &str = "ligrol.db-key";
/// ストアのセッション Cookie 暗号化用のローカル鍵（keyring）。
/// `USER_DB_KEY` とは**別の鍵**にする（用途ごとに分離する）。
pub const USER_SESSION_KEY: &str = "ligrol.session-key";
/// pack のルート鍵（v3 = 方式 C の PRK）の keyring スロットの接頭辞。
///
/// user 名は `ligrol.pack-root-key:<owner_id>`（`docs/spec/10-pack-keys.md`
/// §3.1）。PRK は**アカウントごと**なので `owner_id` をスロットに含める。
pub const PACK_ROOT_KEY_PREFIX: &str = "ligrol.pack-root-key:";

/// `owner_id` の pack ルート鍵スロット名（keyring の user 名）。
pub fn pack_root_key_user(owner_id: &str) -> String {
    format!("{PACK_ROOT_KEY_PREFIX}{owner_id}")
}

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("keyring error: {0}")]
    Keyring(String),
    #[error("secret encoding error: {0}")]
    Encoding(String),
}

#[derive(Clone)]
pub struct SecretStore {
    /// keyring のサービス名。テストでは一意な名前を Owned で持つ。
    service: std::borrow::Cow<'static, str>,
    /// 共有スロットの保存先（macOS の data protection keychain）。
    shared: Option<Arc<dyn SharedKeychain>>,
    /// 旧 file-based keyring へのフォールバックと移行を許可する（アプリ本体）。
    /// MCP は false（プロンプトを出さず fail-closed）。
    migrate_legacy: bool,
    /// このインスタンスがメモリだけを使うか（テスト / サンプルモード）。
    memory: bool,
}

impl Default for SecretStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SecretStore {
    /// アプリ本体用。共有スロットは data protection keychain に置き、
    /// 旧 file-based の値を 1 回だけ移行する。
    pub fn new() -> Self {
        Self::with_mode(true)
    }

    /// MCP（AI）用。共有スロットは data protection keychain だけを見る。
    /// 旧 file-based keyring を読むと許可プロンプトが出るため、触らない。
    pub fn new_ai() -> Self {
        Self::with_mode(false)
    }

    fn with_mode(migrate_legacy: bool) -> Self {
        Self {
            service: std::borrow::Cow::Borrowed(SERVICE),
            shared: platform_shared_keychain(),
            migrate_legacy,
            memory: Self::memory_only(),
        }
    }

    /// テスト用: 共有バックエンドを差し替え、グローバルのメモリ設定に左右されない。
    ///
    /// サービス名もテストごとに一意にする（プロセス内キャッシュは service:user で
    /// 共有されるため、同じ名前だと並列テスト同士で値を取り違える）。
    #[cfg(test)]
    pub(crate) fn for_test(
        shared: Option<Arc<dyn SharedKeychain>>,
        migrate_legacy: bool,
    ) -> Self {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        Self {
            service: std::borrow::Cow::Owned(format!("{SERVICE}.test.{seq}")),
            shared,
            migrate_legacy,
            memory: false,
        }
    }

    /// 以降の `load` / `save` / `delete` を keychain ではなくプロセス内メモリで
    /// 行う（テストのセットアップから呼ぶ）。
    pub fn use_memory_backend() {
        MEMORY_ONLY.store(true, Ordering::SeqCst);
    }

    fn memory_only() -> bool {
        MEMORY_ONLY.load(Ordering::SeqCst)
    }

    pub fn save(&self, user: &str, secret: &str) -> Result<(), SecretError> {
        if self.memory {
            cache_put(cache_key(self.service.as_ref(), user), Some(secret.to_string()));
            return Ok(());
        }
        if is_shared_slot(user)
            && let Some(shared) = &self.shared
        {
            match shared.save(user, secret) {
                Ok(()) => {
                    cache_put(cache_key(self.service.as_ref(), user), Some(secret.to_string()));
                    return Ok(());
                }
                Err(error) => {
                    if !self.migrate_legacy {
                        return Err(error);
                    }
                    // 署名 entitlement の無い開発ビルドなどでは data protection keychain を
                    // 使えない。アプリ本体だけは従来どおり file-based に退避する
                    // （MCP は移行しないので、この場合 MCP からは読めない = fail-closed）。
                    log::warn!("shared keychain unavailable, using file keychain: {error}");
                }
            }
        }
        self.legacy_save(user, secret)?;
        cache_put(cache_key(self.service.as_ref(), user), Some(secret.to_string()));
        Ok(())
    }

    pub fn load(&self, user: &str) -> Result<Option<String>, SecretError> {
        let key = cache_key(self.service.as_ref(), user);
        if let Some(hit) = cache_get(&key) {
            return Ok(hit);
        }
        if self.memory {
            return Ok(None);
        }
        if is_shared_slot(user)
            && let Some(shared) = &self.shared
        {
            match shared.load(user) {
                Ok(Some(value)) => {
                    cache_put(key, Some(value.clone()));
                    return Ok(Some(value));
                }
                Ok(None) => {
                    if !self.migrate_legacy {
                        cache_put(key, None);
                        return Ok(None);
                    }
                    // 初回起動時: 旧 file-based に値があれば data protection keychain へ
                    // 移してから返す。以後 MCP もプロンプト無しで読める。
                    let legacy = self.legacy_load(user)?;
                    if let Some(value) = &legacy {
                        match shared.save(user, value) {
                            Ok(()) => {
                                let _ = self.legacy_delete(user);
                                log::info!("secret slot migrated to data protection keychain");
                            }
                            Err(error) => {
                                log::warn!("failed to migrate secret slot: {error}");
                            }
                        }
                    }
                    cache_put(key, legacy.clone());
                    return Ok(legacy);
                }
                Err(error) => {
                    if !self.migrate_legacy {
                        return Err(error);
                    }
                    log::warn!("shared keychain unavailable, reading file keychain: {error}");
                }
            }
        }
        let value = self.legacy_load(user)?;
        cache_put(key, value.clone());
        Ok(value)
    }

    pub fn delete(&self, user: &str) -> Result<(), SecretError> {
        if self.memory {
            cache_remove(&cache_key(self.service.as_ref(), user));
            return Ok(());
        }
        let mut shared_error = None;
        if is_shared_slot(user)
            && let Some(shared) = &self.shared
            && let Err(error) = shared.delete(user)
        {
            if !self.migrate_legacy {
                return Err(error);
            }
            shared_error = Some(error);
        }
        let legacy = self.legacy_delete(user);
        if let Some(error) = shared_error {
            log::warn!("shared keychain delete failed: {error}");
        }
        if is_shared_slot(user) {
            // 共有スロットの正は data protection keychain。旧 file-based の後始末は
            // best-effort（CI の Linux のように keyring が使えない環境でも削除を成功させる）。
            if let Err(error) = legacy {
                log::warn!("legacy keychain delete failed (ignored): {error}");
            }
        } else {
            legacy?;
        }
        cache_remove(&cache_key(self.service.as_ref(), user));
        Ok(())
    }

    fn legacy_save(&self, user: &str, secret: &str) -> Result<(), SecretError> {
        let entry = keyring::Entry::new(self.service.as_ref(), user)
            .map_err(|e| SecretError::Keyring(e.to_string()))?;
        entry
            .set_password(secret)
            .map_err(|e| SecretError::Keyring(e.to_string()))
    }

    fn legacy_load(&self, user: &str) -> Result<Option<String>, SecretError> {
        let entry = keyring::Entry::new(self.service.as_ref(), user)
            .map_err(|e| SecretError::Keyring(e.to_string()))?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            // 一過性の失敗は覚えない（次回に再試行させる）
            Err(e) => Err(SecretError::Keyring(e.to_string())),
        }
    }

    fn legacy_delete(&self, user: &str) -> Result<(), SecretError> {
        let entry = keyring::Entry::new(self.service.as_ref(), user)
            .map_err(|e| SecretError::Keyring(e.to_string()))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(SecretError::Keyring(e.to_string())),
        }
    }

    /// keyring のスロットに保存された 32 byte 鍵を返す。無ければ新規生成して保存する。
    ///
    /// 用途ごとに **別のスロット**（＝別の鍵）を使う。1 つの鍵を複数の用途で
    /// 使い回すと、片方の漏洩が他方へ波及する。
    fn random_key(&self, slot: &str) -> Result<[u8; 32], SecretError> {
        // 速い経路: 既に保存済みなら読み出しだけ（プロセス内キャッシュで完結する）
        if let Some(key) = self.load_key(slot)? {
            return Ok(key);
        }
        // 生成〜保存はプロセス内で**直列化**する。並行に初回アクセスされると、両方が別々の鍵を
        // 作って後勝ちで保存され、先に返した鍵で暗号化した列が復号できなくなる
        // （付箋メモが空として復元される形で CI に出た。`db_key()` は表示経路から並行に呼ばれる）。
        static KEY_INIT: Mutex<()> = Mutex::new(());
        let _guard = KEY_INIT.lock().unwrap_or_else(|error| error.into_inner());
        // ロックを待つ間に他のスレッドが保存した値を拾う（自分の鍵を返さない）
        if let Some(key) = self.load_key(slot)? {
            return Ok(key);
        }
        let mut key = [0u8; 32];
        rand::TryRng::try_fill_bytes(&mut rand::rngs::SysRng, &mut key)
            .expect("OS RNG is available");
        self.save(slot, &B64.encode(key))?;
        Ok(key)
    }

    /// スロットの 32 byte 鍵を読む（未保存・壊れた値は `None`）。
    fn load_key(&self, slot: &str) -> Result<Option<[u8; 32]>, SecretError> {
        let Some(encoded) = self.load(slot)? else {
            return Ok(None);
        };
        let Ok(decoded) = B64.decode(encoded.trim()) else {
            return Ok(None);
        };
        if decoded.len() != 32 {
            return Ok(None);
        }
        let mut key = [0u8; 32];
        key.copy_from_slice(&decoded);
        Ok(Some(key))
    }

    /// `books.owner_sub` の暗号化用ローカル鍵（32 byte）。無ければ新規生成して保存する。
    /// P1: 起動時に無い場合は新規生成（既存の `owner_sub` は復号不能になるが許容）。
    /// 鍵の BASE64 を keyring に保存する。
    pub fn db_key(&self) -> Result<[u8; 32], SecretError> {
        self.random_key(USER_DB_KEY)
    }

    /// 既に保存済みの DB 鍵を読む。**無ければ生成しない**。
    ///
    /// MCP のような読み取り専用プロセスが鍵を勝手に作ると、既存の暗号文を
    /// 復号できない新しい鍵が保存されてしまう。読み取り経路はこちらを使う。
    pub fn try_db_key(&self) -> Result<Option<[u8; 32]>, SecretError> {
        self.load_key(USER_DB_KEY)
    }

    /// ストアのセッション Cookie の暗号化用ローカル鍵（32 byte）。
    /// `db_key` とは別スロット＝別鍵（用途ごとに分離する）。
    pub fn session_key(&self) -> Result<[u8; 32], SecretError> {
        self.random_key(USER_SESSION_KEY)
    }

    /// `owner_id` の pack ルート鍵（v3 の PRK。値は `PackRootKey::to_base64()`）を読む。
    /// 無ければ `None`（＝この端末に鍵が無い。Drive の bundle から復元する経路がある）。
    ///
    /// DB 鍵（[`Self::db_key`]）・セッション鍵（[`Self::session_key`]）とは
    /// **別スロット**に置く（用途分離。1 つの鍵を使い回さない）。
    pub fn load_pack_root_key(&self, owner_id: &str) -> Result<Option<String>, SecretError> {
        self.load(&pack_root_key_user(owner_id))
    }

    /// `owner_id` の pack ルート鍵（base64）を保存する。
    pub fn save_pack_root_key(&self, owner_id: &str, value: &str) -> Result<(), SecretError> {
        self.save(&pack_root_key_user(owner_id), value)
    }

    /// `owner_id` の pack ルート鍵を削除する（端末を切り離すとき。
    /// 消しても Drive の bundle + `sub` / パスフレーズで復旧できる — 仕様 §5.2/§5.3）。
    pub fn delete_pack_root_key(&self, owner_id: &str) -> Result<(), SecretError> {
        self.delete(&pack_root_key_user(owner_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// メモリバックエンドでは keychain に触れずに読み書きできること。
    /// （テストが実 keychain にアクセスして許可ダイアログやアイテム作成を
    ///   起こさないための経路を検証する）
    #[test]
    fn memory_backend_round_trips_without_keychain() {
        SecretStore::use_memory_backend();
        let store = SecretStore::new();
        assert!(store.load("test-slot").unwrap().is_none());
        store.save("test-slot", "secret-1").unwrap();
        assert_eq!(
            store.load("test-slot").unwrap().as_deref(),
            Some("secret-1"),
            "保存した値が読めること"
        );
        // db_key も keychain を経由せずに取得できること
        let key = store.db_key().unwrap();
        assert_eq!(store.db_key().unwrap(), key, "db_key が安定していること");
        store.delete("test-slot").unwrap();
        assert!(store.load("test-slot").unwrap().is_none());
    }

    /// 初回アクセスが並行しても、全員が**同じ鍵**を受け取ること。
    ///
    /// 生成〜保存を直列化しないと、複数のスレッドが別々の鍵を作って後勝ちで保存し、
    /// 先に返した鍵で暗号化した列が復号できなくなる（CI の Windows で付箋メモが空として
    /// 復元される形で出た。`db_key()` は表示経路から並行に呼ばれる）。
    #[test]
    fn concurrent_first_access_to_a_slot_yields_one_key() {
        SecretStore::use_memory_backend();
        const THREADS: usize = 8;
        const ROUNDS: usize = 20;
        for round in 0..ROUNDS {
            // ラウンドごとに**新しいスロット**を使う（プロセス内キャッシュは共有なので、
            // 既に値があるスロットだと全員が同じ値を読むだけで競合しない）
            let slot = format!("concurrent-slot-{round}");
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(THREADS));
            let handles: Vec<_> = (0..THREADS)
                .map(|_| {
                    let barrier = barrier.clone();
                    let slot = slot.clone();
                    std::thread::spawn(move || {
                        barrier.wait();
                        SecretStore::new().random_key(&slot).unwrap()
                    })
                })
                .collect();
            let keys: Vec<[u8; 32]> = handles.into_iter().map(|h| h.join().unwrap()).collect();
            assert!(
                keys.iter().all(|key| key == &keys[0]),
                "同じスロットで別々の鍵が返っている（round {round}）"
            );
        }
    }

    /// pack のルート鍵（v3）は `owner_id` ごとの別スロットに保存し、
    /// DB 鍵 / セッション鍵と同居させない（用途とアカウントの分離）。
    #[test]
    fn pack_root_key_uses_a_per_owner_slot() {
        SecretStore::use_memory_backend();
        let store = SecretStore::new();
        let (owner_a, owner_b) = ("owner-a-slot-test", "owner-b-slot-test");
        assert!(store.load_pack_root_key(owner_a).unwrap().is_none());
        store.save_pack_root_key(owner_a, "AAA").unwrap();
        store.save_pack_root_key(owner_b, "BBB").unwrap();
        assert_eq!(
            store.load_pack_root_key(owner_a).unwrap().as_deref(),
            Some("AAA")
        );
        assert_eq!(
            store.load_pack_root_key(owner_b).unwrap().as_deref(),
            Some("BBB")
        );
        store.delete_pack_root_key(owner_a).unwrap();
        assert!(store.load_pack_root_key(owner_a).unwrap().is_none());
        assert_eq!(
            store.load_pack_root_key(owner_b).unwrap().as_deref(),
            Some("BBB"),
            "他のアカウントの鍵を消さない"
        );
        // スロット名が用途ごとに別であること（同居させない）。
        assert_ne!(pack_root_key_user(owner_a), USER_DB_KEY);
        assert_ne!(pack_root_key_user(owner_a), USER_SESSION_KEY);
        assert_ne!(pack_root_key_user(owner_a), pack_root_key_user(owner_b));
        assert!(pack_root_key_user(owner_a).starts_with("ligrol.pack-root-key:"));
    }

    /// 共有キーチェーンを使うのは、MCP が読む 3 種類のスロットだけ。
    #[test]
    fn shared_slots_are_only_the_ones_the_ai_process_reads() {
        assert!(is_shared_slot(USER_DB_KEY));
        assert!(is_shared_slot(USER_GOOGLE_PROFILE));
        assert!(is_shared_slot(&pack_root_key_user("owner-1")));
        assert!(!is_shared_slot(USER_SESSION_KEY));
        assert!(!is_shared_slot(USER_GOOGLE));
        assert!(!is_shared_slot(USER_BOOTH));
        assert!(!is_shared_slot(USER_TECHBOOKFEST));
    }

    #[derive(Default)]
    struct FakeShared {
        values: Mutex<HashMap<String, String>>,
        loads: Mutex<usize>,
        saves: Mutex<usize>,
        deletes: Mutex<usize>,
    }

    impl SharedKeychain for FakeShared {
        fn load(&self, user: &str) -> Result<Option<String>, SecretError> {
            *self.loads.lock().unwrap() += 1;
            Ok(self.values.lock().unwrap().get(user).cloned())
        }
        fn save(&self, user: &str, secret: &str) -> Result<(), SecretError> {
            *self.saves.lock().unwrap() += 1;
            self.values
                .lock()
                .unwrap()
                .insert(user.to_string(), secret.to_string());
            Ok(())
        }
        fn delete(&self, user: &str) -> Result<(), SecretError> {
            *self.deletes.lock().unwrap() += 1;
            self.values.lock().unwrap().remove(user);
            Ok(())
        }
    }

    /// 共有スロットは data protection keychain 側に読み書きされる。
    #[test]
    fn shared_slots_use_the_shared_backend() {
        let fake = std::sync::Arc::new(FakeShared::default());
        let store = SecretStore::for_test(Some(fake.clone()), false);

        store.save(USER_DB_KEY, "db-key-value").unwrap();
        assert_eq!(
            fake.values.lock().unwrap().get(USER_DB_KEY).map(String::as_str),
            Some("db-key-value")
        );
        assert_eq!(
            store.load(USER_DB_KEY).unwrap().as_deref(),
            Some("db-key-value")
        );
        store.delete(USER_DB_KEY).unwrap();
        assert!(fake.values.lock().unwrap().get(USER_DB_KEY).is_none());
    }

    /// AI 用（MCP）は、共有キーチェーンに無いときに旧 file-based keyring を
    /// 触らない（プロンプトを出さず、fail-closed）。
    #[test]
    fn ai_mode_does_not_fall_back_to_the_file_keychain() {
        let fake = std::sync::Arc::new(FakeShared::default());
        let store = SecretStore::for_test(Some(fake.clone()), false);

        assert_eq!(store.load(USER_DB_KEY).unwrap(), None);
        assert_eq!(*fake.loads.lock().unwrap(), 1);
    }

    /// AI 用（MCP）は所有者判定に使う google-profile も共有キーチェーンから読み、
    /// 旧 file-based keychain にフォールバックしない（プロンプトを出さない）。
    #[test]
    fn ai_mode_reads_google_profile_from_shared_keychain() {
        let fake = std::sync::Arc::new(FakeShared::default());
        fake.values.lock().unwrap().insert(
            USER_GOOGLE_PROFILE.to_string(),
            r#"{"sub":"owner-sub"}"#.to_string(),
        );
        let store = SecretStore::for_test(Some(fake.clone()), false);

        assert_eq!(
            store.load(USER_GOOGLE_PROFILE).unwrap().as_deref(),
            Some(r#"{"sub":"owner-sub"}"#)
        );
        assert_eq!(*fake.loads.lock().unwrap(), 1);
    }
}
