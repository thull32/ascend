#[derive(Debug, Clone, PartialEq)]
pub struct User {
    pub id: u64,
    pub email: String,
    pub name: String,
    pub nickname: Option<String>,
    pub roles: Vec<String>,
}

pub struct Directory {
    users: Vec<User>,
}

impl Directory {
    pub fn new(users: Vec<User>) -> Self {
        Directory { users }
    }

    /// Emails match case-insensitively (they are ASCII) and ignoring surrounding spaces.
    pub fn find_by_email(&self, email: &str) -> Option<&User> {
        let wanted = email.trim();
        self.users
            .iter()
            .find(|u| u.email.trim().eq_ignore_ascii_case(wanted))
    }

    pub fn with_role(&self, role: &str) -> Vec<&User> {
        self.users
            .iter()
            .filter(|u| has_role(&u.roles, role))
            .collect()
    }

    /// The nickname if the user has one, otherwise the name.
    pub fn display_name(&self, id: u64) -> Option<&str> {
        let user = self.users.iter().find(|u| u.id == id)?;
        Some(label(user.nickname.as_deref(), &user.name))
    }

    /// The directory keeps the new name, so it takes ownership of it.
    pub fn rename(&mut self, id: u64, name: String) -> bool {
        match self.users.iter_mut().find(|u| u.id == id) {
            Some(user) => {
                user.name = name;
                true
            }
            None => false,
        }
    }
}

fn has_role(roles: &[String], role: &str) -> bool {
    roles.iter().any(|r| r == role)
}

fn label<'a>(nickname: Option<&'a str>, name: &'a str) -> &'a str {
    nickname.unwrap_or(name)
}
