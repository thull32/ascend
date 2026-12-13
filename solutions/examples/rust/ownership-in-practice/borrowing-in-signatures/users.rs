use std::borrow::Cow;
use std::fs;
use std::io;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct User {
    pub id: u64,
    pub email: String,
    pub name: String,
    pub nickname: Option<String>,
}

pub fn find_user<'a>(users: &'a [User], email: &str) -> Option<&'a User> {
    let email = email.trim();
    users.iter().find(|u| u.email.eq_ignore_ascii_case(email))
}

pub fn find_user_mut<'a>(users: &'a mut [User], email: &str) -> Option<&'a mut User> {
    let email = email.trim();
    users
        .iter_mut()
        .find(|u| u.email.eq_ignore_ascii_case(email))
}

pub fn display_name(user: &User) -> &str {
    user.nickname.as_deref().unwrap_or(&user.name)
}

pub fn set_nickname(user: &mut User, nickname: String) {
    user.nickname = Some(nickname);
}

pub fn greeting(user: &User, template: Option<&str>) -> String {
    let template = template.unwrap_or("Hello, {name}!");
    template.replace("{name}", &escape_html(display_name(user)))
}

pub fn escape_html(text: &str) -> Cow<'_, str> {
    if !text.contains(['&', '<', '>']) {
        return Cow::Borrowed(text);
    }
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            c => escaped.push(c),
        }
    }
    Cow::Owned(escaped)
}

pub fn load_avatar(path: &Path) -> io::Result<Vec<u8>> {
    fs::read(path)
}

fn main() {
    let mut users = vec![User {
        id: 1,
        email: "ana@example.com".to_string(),
        name: "Ana <admin>".to_string(),
        nickname: None,
    }];
    if let Some(user) = find_user_mut(&mut users, " Ana@Example.com") {
        set_nickname(user, "ana & co".to_string());
    }
    if let Some(user) = find_user(&users, "ana@example.com") {
        println!("{}", greeting(user, None));
    }
    println!("{:?}", users[0].nickname);
    println!("{}", load_avatar(Path::new("avatars/1.png")).is_err());
}
