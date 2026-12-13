#[derive(Debug, Clone)]
pub struct User {
    pub id: u64,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct Event {
    pub user_id: u64,
    pub kind: String,
    pub title: String,
}

pub fn digest(user: User, events: &Vec<Event>) -> String {
    let mut lines: Vec<String> = Vec::new();
    for e in events.clone() {
        if e.user_id == user.id.clone() {
            lines.push(format!("{}: {}", e.kind.clone(), e.title.clone()));
        }
    }
    let mut sorted = lines.clone();
    sorted.sort();
    sorted.join("\n").to_string()
}


fn main() {}
