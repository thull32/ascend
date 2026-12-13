pub trait Rule {
    fn apply(&self, cents: u64) -> u64;
    fn name(&self) -> &'static str;
}

pub struct PercentOff(pub u64);

impl Rule for PercentOff {
    fn apply(&self, cents: u64) -> u64 {
        cents * (100 - self.0) / 100
    }
    fn name(&self) -> &'static str {
        "percent off"
    }
}

fn price_generic<R: Rule>(rule: &R, cents: u64) -> u64 {
    rule.apply(cents)
}

#[inline(never)]
pub fn price_percent(rule: &PercentOff, cents: u64) -> u64 {
    price_generic(rule, cents) // monomorphised for PercentOff, then inlined
}

#[inline(never)]
pub fn price_dyn(rule: &dyn Rule, cents: u64) -> u64 {
    rule.apply(cents) // a call through the vtable
}
