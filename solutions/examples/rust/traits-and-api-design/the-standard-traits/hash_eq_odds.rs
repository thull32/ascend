// aux: how often a HashSet notices that two Eq-equal keys with different hashes are equal
use std::collections::HashSet;
use std::hash::{Hash, Hasher};

pub struct Sku {
    code: String,
}

impl PartialEq for Sku {
    fn eq(&self, other: &Self) -> bool {
        self.code.eq_ignore_ascii_case(&other.code)
    }
}

impl Eq for Sku {}

impl Hash for Sku {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.code.hash(state);
    }
}

fn sku(code: &str) -> Sku {
    Sku {
        code: code.to_string(),
    }
}

fn main() {
    const RUNS: u32 = 100_000;
    let (mut found, mut stored_twice) = (0, 0);
    for _ in 0..RUNS {
        let mut stock = HashSet::new(); // each set gets fresh random hash keys
        stock.insert(sku("AB-12"));
        if stock.contains(&sku("ab-12")) {
            found += 1;
        }
        stock.insert(sku("ab-12"));
        if stock.len() == 2 {
            stored_twice += 1;
        }
    }
    println!("contains(\"ab-12\") was true in {found} of {RUNS} sets");
    println!("both spellings stored as separate keys in {stored_twice} of {RUNS} sets");
}
