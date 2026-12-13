//! Parse, don't validate: the only way to hold an `Email` is to have parsed one.
mod email {
    use std::fmt;
    use std::str::FromStr;

    use serde::{Deserialize, Serialize};

    /// A lowercased address with one `@`, a non-empty local part and a dotted
    /// domain. Outside this module, `parse` and `TryFrom` are the only ways
    /// to make one.
    #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[serde(try_from = "String", into = "String")]
    pub struct Email {
        address: String,
        at: usize,
    }

    #[derive(Debug, PartialEq, thiserror::Error)]
    #[error("not an email address: {0:?}")]
    pub struct InvalidEmail(pub String);

    impl FromStr for Email {
        type Err = InvalidEmail;

        fn from_str(raw: &str) -> Result<Self, Self::Err> {
            let invalid = || InvalidEmail(raw.to_string());
            let address = raw.trim().to_lowercase();
            let at = address.find('@').ok_or_else(invalid)?;
            let (local, domain) = (&address[..at], &address[at + 1..]);
            let dotted = domain.split('.').count() > 1 && !domain.split('.').any(str::is_empty);
            if local.is_empty() || domain.contains('@') || !dotted {
                return Err(invalid());
            }
            Ok(Email { address, at })
        }
    }

    impl TryFrom<String> for Email {
        type Error = InvalidEmail;

        fn try_from(raw: String) -> Result<Self, Self::Error> {
            raw.parse()
        }
    }

    impl From<Email> for String {
        fn from(email: Email) -> String {
            email.address
        }
    }

    impl Email {
        pub fn as_str(&self) -> &str {
            &self.address
        }

        /// Cannot fail: parsing found the `@` and kept its position.
        pub fn domain(&self) -> &str {
            &self.address[self.at + 1..]
        }
    }

    impl fmt::Display for Email {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(&self.address)
        }
    }
}

use email::Email;

/// Downstream code takes the parsed type and never checks again.
fn same_organisation(a: &Email, b: &Email) -> bool {
    a.domain() == b.domain()
}

#[derive(Debug, serde::Deserialize)]
struct LooseEmail(String);

fn main() {
    let ada: Email = " Ada@Example.com ".parse().unwrap();
    let bob: Email = "bob@example.com".parse().unwrap();
    println!("{ada} {}", same_organisation(&ada, &bob));
    println!("{:?}", "ada@".parse::<Email>());
    println!("{:?}", serde_json::from_str::<Email>(r#""no-at-sign""#));
    println!(
        "{:?}",
        serde_json::from_str::<LooseEmail>(r#""no-at-sign""#).map(|loose| loose.0)
    );
}
