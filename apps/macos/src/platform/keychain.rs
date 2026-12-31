//! macOS Keychain 기반 `SecretStore` 구현.

use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};
use weft_core::platform::{PlatformError, PlatformResult, SecretStore};

const SERVICE: &str = "org.weft.app";
const ERR_ITEM_NOT_FOUND: i32 = -25300;

pub struct KeychainSecrets {
    service: String,
}

impl Default for KeychainSecrets {
    fn default() -> Self {
        Self {
            service: SERVICE.to_owned(),
        }
    }
}

impl SecretStore for KeychainSecrets {
    fn get(&self, key: &str) -> PlatformResult<Option<String>> {
        match get_generic_password(&self.service, key) {
            Ok(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|e| PlatformError::Failed(format!("keychain utf8: {e}"))),
            Err(err) if err.code() == ERR_ITEM_NOT_FOUND => Ok(None),
            Err(err) => Err(PlatformError::Failed(format!("keychain get: {err}"))),
        }
    }

    fn set(&self, key: &str, value: &str) -> PlatformResult<()> {
        if value.is_empty() {
            return match delete_generic_password(&self.service, key) {
                Ok(()) => Ok(()),
                Err(err) if err.code() == ERR_ITEM_NOT_FOUND => Ok(()),
                Err(err) => Err(PlatformError::Failed(format!("keychain delete: {err}"))),
            };
        }
        set_generic_password(&self.service, key, value.as_bytes())
            .map_err(|err| PlatformError::Failed(format!("keychain set: {err}")))
    }
}
