use std::fs;
use std::io;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct User {
    pub id: u64,
    pub email: String,
    pub name: String,
    pub nickname: Option<String>,
}

pub fn find_user(users: &Vec<User>, email: String) -> Option<User> {
    for user in users {
        if user.email.to_lowercase() == email.trim().to_lowercase() {
            return Some(user.clone());
        }
    }
    None
}

pub fn display_name(user: &User) -> &String {
    match &user.nickname {
        Some(nickname) => nickname,
        None => &user.name,
    }
}

pub fn set_nickname(user: &mut User, nickname: &String) {
    user.nickname = Some(nickname.clone());
}

pub fn greeting(user: &User, template: &Option<String>) -> String {
    let template = match template {
        Some(t) => t.clone(),
        None => "Hello, {name}!".to_string(),
    };
    template.replace("{name}", &escape_html(display_name(user)))
}

pub fn escape_html(text: &String) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn load_avatar(path: &PathBuf) -> io::Result<Vec<u8>> {
    fs::read(path)
}

fn main() {
    let users = vec![User {
        id: 1,
        email: "ana@example.com".to_string(),
        name: "Ana <admin>".to_string(),
        nickname: None,
    }];
    if let Some(mut user) = find_user(&users, " Ana@Example.com".to_string()) {
        set_nickname(&mut user, &"ana & co".to_string());
        println!("{}", greeting(&user, &None));
    }
    println!("{:?}", users[0].nickname);
    println!("{}", load_avatar(&PathBuf::from("avatars/1.png")).is_err());
}
