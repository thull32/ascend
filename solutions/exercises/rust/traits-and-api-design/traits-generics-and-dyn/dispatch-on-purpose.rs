/// A pricing rule. Rules come from the pricing team's configuration, and the
/// promotions crate adds its own.
pub trait Rule {
    fn apply(&self, cents: u64) -> u64;
}

/// A boxed rule is a rule, so callers holding `Box<dyn Rule>` can pass it anywhere
/// a rule is expected.
impl<R: Rule + ?Sized> Rule for Box<R> {
    fn apply(&self, cents: u64) -> u64 {
        (**self).apply(cents)
    }
}

pub struct PercentOff(pub u64);
pub struct FixedOff(pub u64);

impl Rule for PercentOff {
    fn apply(&self, cents: u64) -> u64 {
        cents * (100 - self.0.min(100)) / 100
    }
}

impl Rule for FixedOff {
    fn apply(&self, cents: u64) -> u64 {
        cents.saturating_sub(self.0)
    }
}

/// Applies every rule in order.
pub fn final_price(cents: u64, rules: &[Box<dyn Rule>]) -> u64 {
    rules.iter().fold(cents, |price, rule| rule.apply(price))
}

/// The lower of two prices, for "whichever saves you more" offers.
pub fn better_of(cents: u64, a: &dyn Rule, b: &dyn Rule) -> u64 {
    a.apply(cents).min(b.apply(cents))
}

/// The final price of each item, computed as the caller pulls them.
pub fn discounted(
    prices: impl IntoIterator<Item = u64>,
    rules: &[Box<dyn Rule>],
) -> impl Iterator<Item = u64> {
    prices.into_iter().map(move |p| final_price(p, rules))
}
