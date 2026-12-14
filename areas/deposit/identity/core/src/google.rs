use std::fmt;

use async_trait::async_trait;

use crate::records::User;

pub const DASCH_DOMAIN: &str = "dasch.swiss";

#[derive(Clone, PartialEq, Eq)]
pub struct GoogleClaims {
    pub email: Option<String>,
    pub email_verified: Option<bool>,
    pub hd: Option<String>,
    pub name: Option<String>,
}

impl fmt::Debug for GoogleClaims {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GoogleClaims")
            .field("email", &self.email.as_ref().map(|_| Redacted))
            .field("email_verified", &self.email_verified)
            .field("hd", &self.hd)
            .field("name", &self.name.as_ref().map(|_| Redacted))
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Admitted {
    email: String,
    name: String,
}

impl Admitted {
    #[must_use]
    pub fn email(&self) -> &str {
        &self.email
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl fmt::Debug for Admitted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Admitted")
            .field("email", &Redacted)
            .field("name", &Redacted)
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a verified {DASCH_DOMAIN} Google account")]
pub struct DomainRefused;

pub fn admit(claims: &GoogleClaims) -> Result<Admitted, DomainRefused> {
    let hd_matches = claims.hd.as_deref().is_some_and(|hd| hd.eq_ignore_ascii_case(DASCH_DOMAIN));
    if !hd_matches || claims.email_verified != Some(true) {
        return Err(DomainRefused);
    }
    let email = User::normalize_email(claims.email.as_deref().ok_or(DomainRefused)?);
    let (local, domain) = email.rsplit_once('@').ok_or(DomainRefused)?;
    let malformed = |c: char| c == '@' || c.is_whitespace() || c.is_control();
    if local.is_empty() || local.contains(malformed) || domain != DASCH_DOMAIN {
        return Err(DomainRefused);
    }
    let name = match claims.name.as_deref().map(str::trim) {
        Some(name) if !name.is_empty() => name.to_string(),
        _ => local.to_string(),
    };
    Ok(Admitted { email, name })
}

struct Redacted;

impl fmt::Debug for Redacted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

macro_rules! secret_newtype {
    ($name:ident) => {
        #[derive(Clone)]
        pub struct $name(String);

        impl $name {
            #[must_use]
            pub fn new(value: String) -> Self {
                Self(value)
            }

            #[must_use]
            pub fn secret(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_tuple(stringify!($name)).field(&Redacted).finish()
            }
        }
    };
}

secret_newtype!(PkceVerifier);
secret_newtype!(Nonce);
secret_newtype!(AuthCode);
secret_newtype!(CsrfState);

#[derive(Debug)]
pub struct Authorization {
    pub url: String,
    pub state: CsrfState,
    pub nonce: Nonce,
    pub verifier: PkceVerifier,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the sign-in provider is unavailable")]
pub struct ProviderUnavailable;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ExchangeError {
    #[error("the authorization code was refused")]
    InvalidGrant,
    #[error("the ID token could not be verified")]
    Unverifiable,
    #[error("the sign-in provider is unavailable")]
    Unavailable,
}

#[async_trait]
pub trait GoogleSignIn: Send + Sync {
    async fn authorization(&self) -> Result<Authorization, ProviderUnavailable>;

    async fn exchange(
        &self,
        code: AuthCode,
        verifier: PkceVerifier,
        nonce: &Nonce,
    ) -> Result<GoogleClaims, ExchangeError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(email: &str) -> GoogleClaims {
        GoogleClaims {
            email: Some(email.to_string()),
            email_verified: Some(true),
            hd: Some(DASCH_DOMAIN.to_string()),
            name: Some("Ada Lovelace".to_string()),
        }
    }

    #[test]
    fn test_admit_a_verified_member_returns_the_normalised_address_and_name() {
        let admitted = admit(&member("Ada.Lovelace@dasch.swiss")).unwrap();
        assert_eq!(admitted.email(), "ada.lovelace@dasch.swiss");
        assert_eq!(admitted.name(), "Ada Lovelace");
    }

    #[test]
    fn test_admit_an_upper_case_domain_is_admitted() {
        let mut claims = member("ada@DASCH.SWISS");
        claims.hd = Some("DaSCH.swiss".to_string());
        assert_eq!(admit(&claims).unwrap().email(), "ada@dasch.swiss");
    }

    #[test]
    fn test_admit_hd_absent_or_other_is_refused() {
        let mut absent = member("ada@dasch.swiss");
        absent.hd = None;
        assert_eq!(admit(&absent), Err(DomainRefused));
        let mut other = member("ada@dasch.swiss");
        other.hd = Some("example.org".to_string());
        assert_eq!(admit(&other), Err(DomainRefused));
    }

    #[test]
    fn test_admit_email_verified_false_or_absent_is_refused() {
        let mut unverified = member("ada@dasch.swiss");
        unverified.email_verified = Some(false);
        assert_eq!(admit(&unverified), Err(DomainRefused));
        let mut absent = member("ada@dasch.swiss");
        absent.email_verified = None;
        assert_eq!(admit(&absent), Err(DomainRefused));
    }

    #[test]
    fn test_admit_an_address_outside_the_domain_is_refused() {
        for email in [
            "x@sub.dasch.swiss",
            "x@dasch.swiss.evil",
            "x@example.org",
            "x@notdasch.swiss",
            "@dasch.swiss",
            "dasch.swiss",
            "a@b@dasch.swiss",
            "a b@dasch.swiss",
            "a\u{7}b@dasch.swiss",
        ] {
            assert_eq!(admit(&member(email)), Err(DomainRefused), "{email}");
        }
        let mut absent = member("x@dasch.swiss");
        absent.email = None;
        assert_eq!(admit(&absent), Err(DomainRefused));
    }

    #[test]
    fn test_admit_without_a_name_takes_the_local_part() {
        let mut absent = member("ada@dasch.swiss");
        absent.name = None;
        assert_eq!(admit(&absent).unwrap().name(), "ada");
        let mut blank = member("ada@dasch.swiss");
        blank.name = Some("  ".to_string());
        assert_eq!(admit(&blank).unwrap().name(), "ada");
    }

    #[test]
    fn test_debug_of_each_secret_shows_no_value() {
        let value = "s3cr3t-value";
        let rendered = [
            format!("{:?}", PkceVerifier::new(value.to_string())),
            format!("{:?}", Nonce::new(value.to_string())),
            format!("{:?}", AuthCode::new(value.to_string())),
            format!("{:?}", CsrfState::new(value.to_string())),
            format!(
                "{:?}",
                Authorization {
                    url: "https://accounts.google.com/o/oauth2/v2/auth".to_string(),
                    state: CsrfState::new(value.to_string()),
                    nonce: Nonce::new(value.to_string()),
                    verifier: PkceVerifier::new(value.to_string()),
                }
            ),
        ];
        for line in rendered {
            assert!(!line.contains(value), "{line}");
            assert!(line.contains("<redacted>"), "{line}");
        }
    }

    #[test]
    fn test_secret_newtypes_implement_no_partial_eq() {
        struct Probe<T>(std::marker::PhantomData<T>);
        trait NoPartialEq {
            const IMPLEMENTS: bool = false;
        }
        impl<T> NoPartialEq for Probe<T> {}
        impl<T: PartialEq> Probe<T> {
            const IMPLEMENTS: bool = true;
        }

        const { assert!(!Probe::<PkceVerifier>::IMPLEMENTS, "compare with secret::code_matches") };
        const { assert!(!Probe::<Nonce>::IMPLEMENTS, "compare with secret::code_matches") };
        const { assert!(!Probe::<AuthCode>::IMPLEMENTS, "compare with secret::code_matches") };
        const { assert!(!Probe::<CsrfState>::IMPLEMENTS, "compare with secret::code_matches") };
        const { assert!(Probe::<String>::IMPLEMENTS, "the probe detects an impl") };
    }

    #[test]
    fn test_debug_of_claims_and_admitted_shows_no_address_or_name() {
        let claims = member("ada@dasch.swiss");
        let admitted = admit(&claims).unwrap();
        for line in [format!("{claims:?}"), format!("{admitted:?}")] {
            assert!(!line.contains("ada"), "{line}");
            assert!(!line.contains("Lovelace"), "{line}");
        }
    }
}
