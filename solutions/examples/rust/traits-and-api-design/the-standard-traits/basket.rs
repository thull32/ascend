use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sku(String);

impl Sku {
    pub fn new(code: &str) -> Sku {
        Sku(code.to_ascii_uppercase())
    }
}

/// A newtype over `Vec<Sku>`: our type, so our trait impls.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Basket(Vec<Sku>);

impl fmt::Display for Basket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, sku) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(", ")?;
            }
            f.write_str(&sku.0)?;
        }
        Ok(())
    }
}

/// `basket.iter().collect()` and `.collect::<Basket>()` both work.
impl FromIterator<Sku> for Basket {
    fn from_iter<I: IntoIterator<Item = Sku>>(iter: I) -> Self {
        Basket(iter.into_iter().collect())
    }
}

/// `basket.extend(more)`.
impl Extend<Sku> for Basket {
    fn extend<I: IntoIterator<Item = Sku>>(&mut self, iter: I) {
        self.0.extend(iter);
    }
}

/// `for sku in basket` consumes it.
impl IntoIterator for Basket {
    type Item = Sku;
    type IntoIter = std::vec::IntoIter<Sku>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// `for sku in &basket` borrows it.
impl<'a> IntoIterator for &'a Basket {
    type Item = &'a Sku;
    type IntoIter = std::slice::Iter<'a, Sku>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl Basket {
    pub fn iter(&self) -> std::slice::Iter<'_, Sku> {
        self.0.iter()
    }
}

fn main() {
    let mut basket: Basket = ["ab-12", "cd-7"].into_iter().map(Sku::new).collect();
    basket.extend([Sku::new("zz-1")]);
    println!("{basket}");
    for sku in &basket {
        print!("{} ", sku.0.len());
    }
    println!();
    let (short, long): (Basket, Basket) = basket.into_iter().partition(|s| s.0.len() < 5);
    println!("short: {short}; long: {long}");
}
