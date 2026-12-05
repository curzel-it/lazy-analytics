use crate::http::{get_status, Request};

/// Decides whether a request comes from an admin, the only one who may read the analytics. The host
/// supplies it: a closure in Rust, or [`Forward`] for a host in another language.
pub trait AdminCheck: Send + Sync {
    fn is_admin(&self, request: &Request) -> bool;
}

impl<F: Fn(&Request) -> bool + Send + Sync> AdminCheck for F {
    fn is_admin(&self, request: &Request) -> bool {
        self(request)
    }
}

/// Asks the host: GETs `url` with the request's `Authorization` and `Cookie` headers, and the caller is
/// an admin when the host answers 200.
pub struct Forward {
    pub url: String,
}

impl AdminCheck for Forward {
    fn is_admin(&self, request: &Request) -> bool {
        let headers: Vec<(&str, &str)> = [("Authorization", "authorization"), ("Cookie", "cookie")]
            .into_iter()
            .filter_map(|(name, key)| request.header(key).map(|v| (name, v)))
            .collect();
        !headers.is_empty() && get_status(&self.url, &headers) == Some(200)
    }
}

/// One fixed secret: the caller is an admin when they send `Authorization: Bearer <secret>`. For an app
/// with no accounts of its own; keep the secret long and random.
pub struct Token {
    pub secret: String,
}

impl AdminCheck for Token {
    fn is_admin(&self, request: &Request) -> bool {
        let Some(given) = request.header("authorization").and_then(|h| h.strip_prefix("Bearer ")) else { return false };
        let (given, secret) = (given.trim().as_bytes(), self.secret.as_bytes());
        // compared in full whatever the first difference, so the time taken says nothing about the secret
        !secret.is_empty() && given.len() == secret.len() && given.iter().zip(secret).fold(0, |acc, (a, b)| acc | (a ^ b)) == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_must_match_in_full() {
        let check = Token { secret: "s3cret-s3cret-s3cret-s3cret".into() };
        let mut request = Request::default();
        assert!(!check.is_admin(&request));
        request.headers.insert("authorization".into(), "Bearer s3cret-s3cret-s3cret-s3cre".into());
        assert!(!check.is_admin(&request));
        request.headers.insert("authorization".into(), "Bearer s3cret-s3cret-s3cret-s3cret".into());
        assert!(check.is_admin(&request));
    }
}
