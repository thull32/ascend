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

/// A boxed rule is a rule, so `&Box<dyn Rule>` and `Box<dyn Rule>` work wherever
/// a `Rule` is expected. The standard library does the same for `Iterator`, `Fn`,
/// `Read` and `Write`.
impl<R: Rule + ?Sized> Rule for Box<R> {
    fn apply(&self, cents: u64) -> u64 {
        (**self).apply(cents)
    }
}

/// Rules arrive at run time, from configuration: a list of trait objects.
pub fn final_price(cents: u64, rules: &[Box<dyn Rule>]) -> u64 {
    rules.iter().fold(cents, |price, rule| rule.apply(price))
}

/// Any two rules, boxed or not, without making the caller allocate.
pub fn better_of(cents: u64, a: &dyn Rule, b: &dyn Rule) -> u64 {
    a.apply(cents).min(b.apply(cents))
}

/// Any source of prices in; a lazy iterator out, whose type stays private.
pub fn discounted(
    prices: impl IntoIterator<Item = u64>,
    rules: &[Box<dyn Rule>],
) -> impl Iterator<Item = u64> {
    prices.into_iter().map(move |p| final_price(p, rules))
}

fn main() {
    let rules: Vec<Box<dyn Rule>> = vec![Box::new(PercentOff(10)), Box::new(FixedOff(500))];
    let prices: Vec<u64> = discounted([12_000, 4_000, 450], &rules).collect();
    println!("{prices:?}");
    println!("{}", better_of(4_000, &PercentOff(10), &FixedOff(500)));
    println!("{}", better_of(4_000, &rules[0], &rules[1]));
}
