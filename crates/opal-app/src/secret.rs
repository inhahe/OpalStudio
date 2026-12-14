//! The user's Hugging Face token, with which a gated model is downloaded (design.md, *AI
//! models*): kept by Windows, in Credential Manager, on this computer alone; never in the
//! preferences file nor anywhere else the editor writes, nor shown again once kept. It is read
//! when such a download begins and sent to Hugging Face alone (`opal_ai::fetch`), and
//! forgotten when the user asks. Elsewhere than Windows, and in tests, it is kept only while
//! the editor runs.

/// Where Credential Manager keeps it (Control Panel › Credential Manager › Windows Credentials).
#[cfg(windows)]
const TARGET: &str = "Opal Studio/Hugging Face token";

/// The token kept, if one is; or why it could not be read.
pub fn token() -> Result<Option<String>, String> {
    kept::get(KEPT)
}

/// Whether a token is kept, or why that could not be read (what was read wiped at once).
pub fn is_kept() -> Result<bool, String> {
    use zeroize::Zeroize;
    let mut token = token()?;
    let kept = token.is_some();
    token.zeroize();
    Ok(kept)
}

/// Keeps `token` (as pasted: the spaces around it taken away), in place of any kept before; or
/// says why not (nothing pasted, or not a token, or Credential Manager refused).
pub fn keep(token: &str) -> Result<(), String> {
    let token = token.trim();
    if token.is_empty() {
        return Err("Paste a token first.".into());
    }
    // (A token is hf_ and letters and digits: anything else, another service's key say, was
    // pasted by mistake.)
    let letters = token.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b));
    if !token.starts_with("hf_") || token.len() > 256 || !letters {
        return Err("That is not a Hugging Face token: one begins hf_ and has no spaces.".into());
    }
    kept::set(KEPT, token)
}

/// Forgets the token kept, if any; or says why it could not.
pub fn forget() -> Result<(), String> {
    kept::delete(KEPT)
}

/// The name the token is kept under: Credential Manager's target, on Windows (but in tests).
#[cfg(all(windows, not(test)))]
const KEPT: &str = TARGET;
#[cfg(not(all(windows, not(test))))]
const KEPT: &str = "token";

/// Credential Manager's credentials, by target name.
#[cfg(windows)]
mod credentials {
    use keyring_core::{CredentialStore, Entry, Error};
    use std::sync::Arc;

    /// The entry named `target`, kept on this computer alone (not roaming with a domain
    /// profile).
    fn entry(target: &str) -> Result<Entry, String> {
        let store: Arc<CredentialStore> = windows_native_keyring_store::Store::new().map_err(|e| e.to_string())?;
        let how = std::collections::HashMap::from([("target", target), ("persistence", "Local")]);
        Entry::new_in_store_with_modifiers(&store, "Opal Studio", "Hugging Face", &how).map_err(|e| e.to_string())
    }

    pub fn get(target: &str) -> Result<Option<String>, String> {
        match entry(target)?.get_password() {
            Ok(token) => Ok(Some(token)),
            Err(Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn set(target: &str, token: &str) -> Result<(), String> {
        entry(target)?.set_password(token).map_err(|e| e.to_string())
    }

    pub fn delete(target: &str) -> Result<(), String> {
        match entry(target)?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Kept while the editor runs, by name.
#[cfg(not(all(windows, not(test))))]
mod in_memory {
    use std::collections::HashMap;
    use std::sync::Mutex;

    static KEPT: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

    pub fn get(name: &str) -> Result<Option<String>, String> {
        Ok(KEPT.lock().map_err(|e| e.to_string())?.as_ref().and_then(|k| k.get(name).cloned()))
    }

    pub fn set(name: &str, token: &str) -> Result<(), String> {
        KEPT.lock().map_err(|e| e.to_string())?.get_or_insert_with(HashMap::new).insert(name.into(), token.into());
        Ok(())
    }

    pub fn delete(name: &str) -> Result<(), String> {
        if let Some(k) = KEPT.lock().map_err(|e| e.to_string())?.as_mut() {
            k.remove(name);
        }
        Ok(())
    }
}

#[cfg(all(windows, not(test)))]
use credentials as kept;
#[cfg(not(all(windows, not(test))))]
use in_memory as kept;

/// Where the token is kept, as the user is told.
#[cfg(windows)]
pub const KEPT_IN: &str = "in Windows Credential Manager, on this computer alone";
#[cfg(not(windows))]
pub const KEPT_IN: &str = "until the editor closes";

/// In tests, held by a test that changes the token kept, so that no other does meanwhile.
#[cfg(test)]
pub fn lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// In tests, as if a token were kept (`Some`) or none (`None`), for the test's run.
#[cfg(test)]
pub fn pretend(token: Option<&str>) {
    match token {
        Some(t) => kept::set(KEPT, t).unwrap(),
        None => kept::delete(KEPT).unwrap(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_kept_until_forgotten_and_what_is_not_one_refused() {
        // (Under a name of the test's own, so that tests running beside it are not disturbed.)
        let name = "token-test";
        assert_eq!(kept::get(name), Ok(None));
        kept::set(name, "hf_abc").unwrap();
        assert_eq!(kept::get(name), Ok(Some("hf_abc".into())));
        kept::delete(name).unwrap();
        assert_eq!(kept::get(name), Ok(None));
        for wrong in ["", "   ", "hf_a b", "Bearer hf_abc", "hf_abc\n x", "ghp_abc", "sk-proj-abc"] {
            assert!(keep(wrong).is_err(), "{wrong:?} kept");
        }
    }

    /// Credential Manager itself: a credential of the test's own, written, read, replaced and
    /// deleted (on Windows; it is left as it was).
    #[cfg(windows)]
    #[test]
    fn credential_manager_keeps_a_token_until_it_is_deleted() {
        let target = format!("{TARGET} (test {})", std::process::id());
        assert_eq!(credentials::get(&target), Ok(None));
        credentials::set(&target, "hf_first").unwrap();
        credentials::set(&target, "hf_second").unwrap();
        let read = credentials::get(&target);
        credentials::delete(&target).unwrap();
        assert_eq!(read, Ok(Some("hf_second".into())));
        assert_eq!(credentials::get(&target), Ok(None));
        // Deleting what is not there is no error.
        credentials::delete(&target).unwrap();
    }
}
