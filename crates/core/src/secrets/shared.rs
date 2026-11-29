//! macOS の data protection keychain（アプリ本体と `ligrol-mcp` で共有するスロット）。
//!
//! file-based keychain の ACL は実行ファイル単位で、同じ Team で署名しても
//! `ligrol-mcp` は「別アプリ」として毎回許可を求められる。data protection keychain は
//! 署名 entitlement の `keychain-access-groups` でアクセス制御するため、
//! 同じグループを宣言したプロセス同士はプロンプト無しで共有できる（TN3137）。

use super::{KEYCHAIN_GROUP, SERVICE, SecretError, SharedKeychain};
use core_foundation::data::CFData;
use security_framework::item::{
    ItemAddOptions, ItemAddValue, ItemClass, ItemSearchOptions, Location, SearchResult,
};

/// `errSecItemNotFound`。
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

pub(super) struct DataProtectionKeychain;

impl DataProtectionKeychain {
    /// 共通の検索条件（data protection keychain・共有グループ）。
    fn query(user: &str) -> ItemSearchOptions {
        let mut search = ItemSearchOptions::new();
        search
            .class(ItemClass::generic_password())
            .service(SERVICE)
            .account(user)
            .access_group(KEYCHAIN_GROUP)
            // 旧 file-based keychain を検索対象にしない（ACL プロンプトを避ける）。
            .ignore_legacy_keychains();
        search
    }
}

impl SharedKeychain for DataProtectionKeychain {
    fn load(&self, user: &str) -> Result<Option<String>, SecretError> {
        let mut search = Self::query(user);
        search.load_data(true).limit(1i64);
        match search.search() {
            Ok(results) => {
                for result in results {
                    if let SearchResult::Data(bytes) = result {
                        return String::from_utf8(bytes)
                            .map(Some)
                            .map_err(|error| SecretError::Encoding(error.to_string()));
                    }
                }
                Ok(None)
            }
            Err(error) if error.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(None),
            Err(error) => Err(SecretError::Keyring(format!(
                "data protection keychain: {error}"
            ))),
        }
    }

    fn save(&self, user: &str, secret: &str) -> Result<(), SecretError> {
        // 既存項目は delete → add で置き換える（add は重複で errSecDuplicateItem）。
        let _ = self.delete(user);
        let mut add = ItemAddOptions::new(ItemAddValue::Data {
            class: ItemClass::generic_password(),
            data: CFData::from_buffer(secret.as_bytes()),
        });
        add.set_service(SERVICE)
            .set_account_name(user)
            .set_access_group(KEYCHAIN_GROUP)
            .set_location(Location::DataProtectionKeychain);
        add.add().map_err(|error| {
            SecretError::Keyring(format!("data protection keychain: {error}"))
        })
    }

    fn delete(&self, user: &str) -> Result<(), SecretError> {
        match Self::query(user).delete() {
            Ok(()) => Ok(()),
            Err(error) if error.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(()),
            Err(error) => Err(SecretError::Keyring(format!(
                "data protection keychain: {error}"
            ))),
        }
    }
}
