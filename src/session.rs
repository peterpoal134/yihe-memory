use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

pub const SESSION_TTL_SECONDS: u64 = 3600;
const MAX_SESSIONS: usize = 64;
const TOKEN_BYTES: usize = 32;

pub struct Sessions {
    password: Vec<u8>,
    active: HashMap<String, Instant>,
    ttl: Duration,
}

impl Sessions {
    pub fn new(password: &str) -> Result<Self, String> {
        if password.trim().is_empty() {
            return Err("admin password must be configured".into());
        }
        Ok(Self {
            password: password.as_bytes().to_vec(),
            active: HashMap::new(),
            ttl: Duration::from_secs(SESSION_TTL_SECONDS),
        })
    }

    pub fn login(&mut self, password: &str) -> Result<Option<String>, String> {
        if !password_matches(&self.password, password.as_bytes()) {
            return Ok(None);
        }
        let now = Instant::now();
        self.active.retain(|_, deadline| *deadline > now);
        if self.active.len() >= MAX_SESSIONS {
            return Err("admin session limit reached".into());
        }
        let token = random_token()?;
        if self.active.contains_key(&token) {
            return Err("unable to issue a fresh admin session".into());
        }
        self.active.insert(token.clone(), now + self.ttl);
        Ok(Some(token))
    }

    /// Only the HttpOnly portion leaves the server. A browser origin or a native
    /// admin client must supply its own independent context on every request.
    pub(crate) fn login_bound(
        &mut self,
        password: &str,
        context: &str,
    ) -> Result<Option<String>, String> {
        if context.len() != 64 || !context.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(None);
        }
        let Some(cookie) = self.login(password)? else {
            return Ok(None);
        };
        let deadline = self.active.remove(&cookie).ok_or("invalid session")?;
        self.active.insert(format!("{context}:{cookie}"), deadline);
        Ok(Some(cookie))
    }

    pub fn is_valid(&mut self, token: &str) -> bool {
        let now = Instant::now();
        match self.active.get(token) {
            Some(deadline) if *deadline > now => true,
            Some(_) => {
                self.active.remove(token);
                false
            }
            None => false,
        }
    }

    pub fn logout(&mut self, token: &str) -> bool {
        self.active.remove(token).is_some()
    }
}

// Performs a fixed number of comparisons for the configured password length,
// including when the supplied password's length is different.
pub(crate) fn password_matches(expected: &[u8], supplied: &[u8]) -> bool {
    let mut difference = expected.len() ^ supplied.len();
    for (i, &byte) in expected.iter().enumerate() {
        difference |= usize::from(byte ^ supplied.get(i).copied().unwrap_or(0));
    }
    std::hint::black_box(difference) == 0
}

#[cfg(windows)]
pub(crate) fn random_token() -> Result<String, String> {
    const USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;

    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(
            algorithm: *mut std::ffi::c_void,
            buffer: *mut u8,
            length: u32,
            flags: u32,
        ) -> i32;
    }

    let mut buffer = [0_u8; TOKEN_BYTES];
    // A null handle is required for the system-selected RNG. The array is
    // initialized, writable and live for the call and matches its length.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buffer.as_mut_ptr(),
            TOKEN_BYTES as u32,
            USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status < 0 {
        return Err("unable to generate an admin session token".into());
    }
    let mut token = String::with_capacity(TOKEN_BYTES * 2);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for b in buffer {
        token.push(HEX[usize::from(b >> 4)] as char);
        token.push(HEX[usize::from(b & 15)] as char);
    }
    Ok(token)
}

#[cfg(not(windows))]
pub(crate) fn random_token() -> Result<String, String> {
    Err("admin session token generation requires Windows".into())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn login_rejects_wrong_password_and_issues_independent_tokens() {
        assert!(Sessions::new(" \t").is_err());
        let mut sessions = Sessions::new("测试-Passphrase").unwrap();
        assert_eq!(sessions.login("测试-Passphras").unwrap(), None);
        assert_eq!(sessions.login("测试-Passphrasf").unwrap(), None);
        let token1 = sessions.login("测试-Passphrase").unwrap().unwrap();
        let token2 = sessions.login("测试-Passphrase").unwrap().unwrap();
        assert_ne!(token1, token2);
        assert_eq!(token1.len(), 64);
        assert!(token1.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(sessions.is_valid(&token1));
        assert!(sessions.is_valid(&token2));
        assert!(sessions.logout(&token1));
        assert!(!sessions.is_valid(&token1));
        assert!(sessions.is_valid(&token2));
    }

    #[test]
    fn expired_tokens_are_rejected_and_pruned() {
        let mut sessions = Sessions::new("test-only").unwrap();
        let token = sessions.login("test-only").unwrap().unwrap();
        sessions.active.insert(token.clone(), Instant::now());
        assert!(!sessions.is_valid(&token));
        assert!(!sessions.active.contains_key(&token));
    }

    #[test]
    fn bounded_sessions_allow_new_login_after_revocation() {
        let mut sessions = Sessions::new("test-only").unwrap();
        let mut token = String::new();
        for _ in 0..MAX_SESSIONS {
            token = sessions.login("test-only").unwrap().unwrap();
        }
        assert!(sessions.login("test-only").is_err());
        assert!(sessions.logout(&token));
        assert!(sessions.login("test-only").unwrap().is_some());
    }
}

#[cfg(test)]
#[test]
fn browser_session_requires_both_halves() {
    let mut s = Sessions::new("fixture-secret-local").unwrap();
    let a = "a".repeat(64);
    let b = "b".repeat(64);
    let k = s.login_bound("fixture-secret-local", &a).unwrap().unwrap();
    assert!(!s.is_valid(&k));
    assert!(!s.is_valid(&format!("{b}:{k}")));
    let full = format!("{a}:{k}");
    assert!(s.is_valid(&full));
    assert!(s.logout(&full));
    assert!(!s.is_valid(&full));
}
