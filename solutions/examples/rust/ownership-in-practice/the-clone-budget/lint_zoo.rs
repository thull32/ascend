// aux: shows that unnecessary_to_owned, large_types_passed_by_value, redundant_clone, implicit_clone and clone_on_ref_ptr each fire on clippy 0.1.98
use std::collections::HashSet;
use std::rc::Rc;

#[derive(Clone, Copy)]
struct Histogram {
    buckets: [u64; 64],
}

fn total(h: Histogram) -> u64 {
    h.buckets.iter().sum()
}

fn is_admin(admins: &HashSet<String>, name: &str) -> bool {
    admins.contains(&name.to_string())
}

fn log_line(prefix: &str, line: &str) -> String {
    format!("{prefix} {line}")
}

fn main() {
    let h = Histogram { buckets: [1; 64] };
    println!("{}", total(h));
    let admins = HashSet::from(["ana".to_string()]);
    println!("{}", is_admin(&admins, "ana"));
    let user: &str = "bo";
    println!("{}", log_line(&user.to_string(), "logged in"));
    let prefix = String::from("[api]");
    println!("{}", log_line(&prefix.to_owned(), "started"));
    let shared = Rc::new(prefix);
    let again = shared.clone();
    println!("{again}");
}
