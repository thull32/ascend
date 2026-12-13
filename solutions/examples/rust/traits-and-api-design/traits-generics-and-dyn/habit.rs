pub trait Rule {
    fn apply(&self, cents: u64) -> u64;
}

pub struct PercentOff(pub u64);
pub struct FixedOff(pub u64);

impl Rule for PercentOff {
    fn apply(&self, cents: u64) -> u64 {
        cents * (100 - self.0) / 100
    }
}

impl Rule for FixedOff {
    fn apply(&self, cents: u64) -> u64 {
        cents.saturating_sub(self.0)
    }
}

pub fn final_price(cents: u64, rules: &Vec<Box<dyn Rule>>) -> u64 {
    let mut price = cents;
    for rule in rules {
        price = rule.apply(price);
    }
    price
}

pub fn better_of(cents: u64, a: &Box<dyn Rule>, b: &Box<dyn Rule>) -> u64 {
    a.apply(cents).min(b.apply(cents))
}

pub fn discounted<'a>(
    prices: Box<dyn Iterator<Item = u64> + 'a>,
    rules: &'a Vec<Box<dyn Rule>>,
) -> Box<dyn Iterator<Item = u64> + 'a> {
    Box::new(prices.map(move |p| final_price(p, rules)))
}

fn main() {
    let rules: Vec<Box<dyn Rule>> = vec![Box::new(PercentOff(10)), Box::new(FixedOff(500))];
    let basket = vec![12_000, 4_000, 450];
    let prices: Vec<u64> = discounted(Box::new(basket.into_iter()), &rules).collect();
    println!("{prices:?}");
    let ten: Box<dyn Rule> = Box::new(PercentOff(10));
    let five: Box<dyn Rule> = Box::new(FixedOff(500));
    println!("{}", better_of(4_000, &ten, &five));
}
