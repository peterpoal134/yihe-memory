//! An ingress adapter's identity and authorization bindings.
//! Secrets and bindings are supplied by the host, never by a request body.

use std::{collections::HashMap, fmt};

pub struct Binding<'a> {
    pub sender: &'a str,
    pub conversation: &'a str,
    pub scope: &'a str,
}

pub struct Authorized<'a> {
    pub channel: &'a str,
    pub scope: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthError {
    InvalidConfig,
    DuplicateBinding,
    InvalidBearer,
    UnknownBinding,
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidConfig => "invalid adapter configuration",
            Self::DuplicateBinding => "duplicate adapter identity binding",
            Self::InvalidBearer => "invalid authorization",
            Self::UnknownBinding => "unknown adapter identity binding",
        })
    }
}

impl std::error::Error for AuthError {}

pub struct AdapterAuth {
    channel: String,
    token: String,
    scopes: HashMap<String, HashMap<String, String>>,
    #[cfg(windows)]
    literal_history: bool,
}

impl AdapterAuth {
    pub(crate) fn sole_qq_owner(&self) -> Option<&str> {
        if self.channel != "QQ" {
            return None;
        }
        let mut owners = self.scopes.iter().filter(|(_, rows)| {
            rows.get("yihe-qq-owner-private-v1")
                .is_some_and(|s| s == "private:owner")
        });
        let first = owners.next()?.0.as_str();
        owners.next().is_none().then_some(first)
    }

    pub fn new(channel: &str, token: &str, bindings: &[Binding<'_>]) -> Result<Self, AuthError> {
        if !valid_field(channel) || token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err(AuthError::InvalidConfig);
        }

        let mut scopes: HashMap<String, HashMap<String, String>> = HashMap::new();
        for b in bindings {
            if ![b.sender, b.conversation, b.scope]
                .into_iter()
                .all(valid_field)
            {
                return Err(AuthError::InvalidConfig);
            }
            let by_conversation = scopes.entry(b.sender.into()).or_default();
            if by_conversation
                .insert(b.conversation.into(), b.scope.into())
                .is_some()
            {
                return Err(AuthError::DuplicateBinding);
            }
        }
        Ok(Self {
            channel: channel.into(),
            token: token.into(),
            scopes,
            #[cfg(windows)]
            literal_history: false,
        })
    }

    #[cfg(windows)]
    pub(crate) fn with_literal_history(mut self, enabled: bool) -> Self {
        self.literal_history = enabled;
        self
    }

    #[cfg(windows)]
    pub(crate) fn allows_literal_history(&self) -> bool {
        self.literal_history
    }

    pub(crate) fn authenticate_bearer(&self, authorization: &str) -> Result<(), AuthError> {
        let (scheme, presented) = authorization
            .split_once(' ')
            .ok_or(AuthError::InvalidBearer)?;
        if !scheme.eq_ignore_ascii_case("Bearer")
            || !token_matches(self.token.as_bytes(), presented.as_bytes())
        {
            return Err(AuthError::InvalidBearer);
        }
        Ok(())
    }

    pub fn authorize(
        &self,
        authorization: &str,
        sender: &str,
        conversation: &str,
    ) -> Result<Authorized<'_>, AuthError> {
        self.authenticate_bearer(authorization)?;
        let scope = self
            .scopes
            .get(sender)
            .and_then(|conversations| conversations.get(conversation))
            .ok_or(AuthError::UnknownBinding)?;
        Ok(Authorized {
            channel: &self.channel,
            scope,
        })
    }
}

fn valid_field(field: &str) -> bool {
    !field.is_empty() && field == field.trim() && !field.chars().any(char::is_control)
}

// Do not exit on the first differing byte.
fn token_matches(expected: &[u8], actual: &[u8]) -> bool {
    let mut diff = expected.len() ^ actual.len();
    for (index, &byte) in expected.iter().enumerate() {
        diff |= usize::from(byte ^ actual.get(index).copied().unwrap_or(0));
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> AdapterAuth {
        AdapterAuth::new(
            "qq",
            "fixture-secret",
            &[
                Binding {
                    sender: "001",
                    conversation: "one",
                    scope: "owner",
                },
                Binding {
                    sender: "002",
                    conversation: "two",
                    scope: "owner",
                },
                Binding {
                    sender: "001",
                    conversation: "two",
                    scope: "separate",
                },
            ],
        )
        .unwrap()
    }

    #[test]
    fn known_exact_pairs_select_configured_channel_and_scope() {
        let auth = config();
        let owner = auth
            .authorize("Bearer fixture-secret", "001", "one")
            .unwrap();
        assert_eq!((owner.channel, owner.scope), ("qq", "owner"));
        assert_eq!(
            auth.authorize("bearer fixture-secret", "002", "two")
                .unwrap()
                .scope,
            "owner"
        );
        assert_eq!(
            auth.authorize("Bearer fixture-secret", "001", "two")
                .unwrap()
                .scope,
            "separate"
        );
        for (sender, conversation) in [
            ("002", "one"),
            ("1", "one"),
            ("001", "One"),
            ("001 ", "one"),
        ] {
            assert_eq!(
                auth.authorize("Bearer fixture-secret", sender, conversation)
                    .err(),
                Some(AuthError::UnknownBinding)
            );
        }
    }

    #[test]
    fn wrong_bearers_disclose_no_binding_information() {
        let auth = config();
        for bearer in [
            "",
            "Basic fixture-secret",
            "Bearer unknown",
            "Bearer  fixture-secret",
            "Bearer fixture-secret ",
            "Bearer fixture-secre",
            "Bearer fixture-secrex",
        ] {
            assert_eq!(
                auth.authorize(bearer, "001", "one").err(),
                Some(AuthError::InvalidBearer)
            );
            assert_eq!(
                auth.authorize(bearer, "unknown", "one").err(),
                Some(AuthError::InvalidBearer)
            );
        }
    }

    #[test]
    fn duplicate_bindings_and_invalid_fields_are_rejected() {
        let records = [
            Binding {
                sender: "001",
                conversation: "one",
                scope: "owner",
            },
            Binding {
                sender: "001",
                conversation: "one",
                scope: "other",
            },
        ];
        assert_eq!(
            AdapterAuth::new("qq", "fixture-secret", &records).err(),
            Some(AuthError::DuplicateBinding)
        );
        assert_eq!(
            AdapterAuth::new("qq", "", &[]).err(),
            Some(AuthError::InvalidConfig)
        );
        assert_eq!(
            AdapterAuth::new("qq", "bad token", &[]).err(),
            Some(AuthError::InvalidConfig)
        );
        let invalid = [Binding {
            sender: "001",
            conversation: "one",
            scope: " ",
        }];
        assert_eq!(
            AdapterAuth::new("qq", "fixture-secret", &invalid).err(),
            Some(AuthError::InvalidConfig)
        );
    }
}
