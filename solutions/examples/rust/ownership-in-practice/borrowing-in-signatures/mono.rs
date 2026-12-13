// aux: how many copies of a generic function's body the compiler emits, with and without an inner function
use std::hint::black_box;
use std::path::{Path, PathBuf};

/// Counts the non-empty, non-comment lines of a file's text (the file is
/// passed in as text so the example needs no file system).
#[inline(never)]
pub fn count_generic<P: AsRef<Path>>(path: P, text: &str) -> (String, usize) {
    let path = path.as_ref();
    let mut n = 0;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        n += 1;
    }
    (format!("{}: {n} lines", path.display()), n)
}

#[inline(never)]
pub fn count_inner<P: AsRef<Path>>(path: P, text: &str) -> (String, usize) {
    #[inline(never)]
    fn inner(path: &Path, text: &str) -> (String, usize) {
        let mut n = 0;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                continue;
            }
            n += 1;
        }
        (format!("{}: {n} lines", path.display()), n)
    }
    inner(path.as_ref(), text)
}

fn main() {
    let text = black_box("a\n\n# c\nb\n");
    let owned = PathBuf::from("b.conf");
    println!("{:?}", count_generic("a.conf", text));
    println!("{:?}", count_generic(String::from("a.conf"), text));
    println!("{:?}", count_generic(Path::new("a.conf"), text));
    println!("{:?}", count_generic(&owned, text));
    println!("{:?}", count_inner("a.conf", text));
    println!("{:?}", count_inner(String::from("a.conf"), text));
    println!("{:?}", count_inner(Path::new("a.conf"), text));
    println!("{:?}", count_inner(&owned, text));
}
