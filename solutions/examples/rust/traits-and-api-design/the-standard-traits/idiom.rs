use std::collections::{BTreeSet, HashMap};
use std::error::Error;
use std::fmt;
use std::str::FromStr;

/// A stock-keeping unit: two letters, a dash, digits, such as `AB-12`.
///
/// Stored in canonical (upper) case, so the derived `Eq`, `Hash` and `Ord`
/// compare the canonical form and agree with each other by construction.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sku(String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseSkuError {
    input: String,
}

impl fmt::Display for ParseSkuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}` is not a sku (expected two letters, a dash, digits)", self.input)
    }
}

impl Error for ParseSkuError {}

impl FromStr for Sku {
    type Err = ParseSkuError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let code = s.trim();
        let valid = code.split_once('-').is_some_and(|(letters, digits)| {
            letters.len() == 2
                && letters.bytes().all(|b| b.is_ascii_alphabetic())
                && !digits.is_empty()
                && digits.bytes().all(|b| b.is_ascii_digit())
        });
        if valid {
            Ok(Sku(code.to_ascii_uppercase()))
        } else {
            Err(ParseSkuError {
                input: s.to_string(),
            })
        }
    }
}

/// The canonical form, which is also what a user should see.
impl fmt::Display for Sku {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for Sku {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<Sku> for String {
    fn from(sku: Sku) -> String {
        sku.0
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut stock: HashMap<Sku, u32> = HashMap::new();
    stock.insert("AB-12".parse()?, 5);
    let wanted: Sku = "ab-12".parse()?;
    println!("{wanted} in stock: {:?}", stock.get(&wanted));

    let shelf: BTreeSet<Sku> = ["zz-1", "ab-12", "AB-12", "cd-7"]
        .iter()
        .map(|s| s.parse())
        .collect::<Result<_, _>>()?;
    println!("{shelf:?}");

    let owned: String = wanted.into();
    println!("{owned}");
    println!("{}", "AB12".parse::<Sku>().unwrap_err());
    Ok(())
}
