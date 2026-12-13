#[derive(Debug, PartialEq, Eq)]
pub enum SignupError {
    InvalidEmail(String),
    InvalidUsername(String),
}

/// What the sign-up form posts, unchecked.
pub struct SignupForm<'a> {
    pub email: &'a str,
    pub username: &'a str,
}

/// Parsed values. Outside this module, `parse` is the only way to make one.
mod parsed {
    use std::str::FromStr;

    use super::SignupError;

    /// A trimmed, lowercased address with one `@`, a non-empty local part
    /// and a dotted domain with no empty labels.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Email {
        address: String,
        at: usize,
    }

    impl FromStr for Email {
        type Err = SignupError;

        fn from_str(raw: &str) -> Result<Self, Self::Err> {
            let invalid = || SignupError::InvalidEmail(raw.to_string());
            let address = raw.trim().to_lowercase();
            let at = address.find('@').ok_or_else(invalid)?;
            let (local, domain) = (&address[..at], &address[at + 1..]);
            let dotted = domain.contains('.') && !domain.split('.').any(str::is_empty);
            if local.is_empty() || domain.contains('@') || !dotted {
                return Err(invalid());
            }
            Ok(Email { address, at })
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

    /// 3 to 20 ASCII letters, digits or underscores.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Username(String);

    impl FromStr for Username {
        type Err = SignupError;

        fn from_str(raw: &str) -> Result<Self, Self::Err> {
            let allowed = |c: char| c.is_ascii_alphanumeric() || c == '_';
            if (3..=20).contains(&raw.len()) && raw.chars().all(allowed) {
                Ok(Username(raw.to_string()))
            } else {
                Err(SignupError::InvalidUsername(raw.to_string()))
            }
        }
    }

    impl Username {
        pub fn as_str(&self) -> &str {
            &self.0
        }
    }
}

pub use parsed::{Email, Username};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    email: Email,
    username: Username,
}

impl User {
    pub fn email(&self) -> &str {
        self.email.as_str()
    }

    pub fn username(&self) -> &str {
        self.username.as_str()
    }
}

pub fn sign_up(form: &SignupForm) -> Result<User, SignupError> {
    Ok(User {
        email: form.email.parse()?,
        username: form.username.parse()?,
    })
}

pub fn change_email(user: &mut User, raw: &str) -> Result<(), SignupError> {
    user.email = raw.parse()?;
    Ok(())
}

pub fn welcome_line(user: &User) -> String {
    format!(
        "Welcome, {}! We will write to {}.",
        user.username.as_str(),
        user.email.as_str()
    )
}

pub fn same_organisation(a: &User, b: &User) -> bool {
    a.email.domain() == b.email.domain()
}
