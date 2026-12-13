use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// Ported from a Python class and its dunder methods.
pub struct Sku {
    code: String,
}

impl Sku {
    /// Python: the `from_str` classmethod. Two letters, a dash, digits.
    pub fn from_str(s: &str) -> Option<Sku> {
        let code = s.trim();
        let (letters, digits) = code.split_once('-')?;
        let ok = letters.len() == 2
            && letters.bytes().all(|b| b.is_ascii_alphabetic())
            && !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit());
        ok.then(|| Sku {
            code: code.to_string(),
        })
    }

    /// Python: `__str__`.
    pub fn to_string(&self) -> String {
        self.code.to_uppercase()
    }
}

/// Python: `__eq__`, which compared `self.code.upper()`.
impl PartialEq for Sku {
    fn eq(&self, other: &Self) -> bool {
        self.code.eq_ignore_ascii_case(&other.code)
    }
}

impl Eq for Sku {}

/// Python: `__hash__`, which returned `hash(self.code)`.
impl Hash for Sku {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.code.hash(state);
    }
}

fn main() {
    let mut stock: HashMap<Sku, u32> = HashMap::new();
    stock.insert(Sku::from_str("AB-12").unwrap(), 5);
    let wanted = Sku::from_str("ab-12").unwrap();
    println!("{} in stock: {:?}", wanted.to_string(), stock.get(&wanted));
}
