/// Every rule the pricing service supports. Adding one is a change to this crate.
#[derive(Debug, Clone, PartialEq)]
pub enum Rule {
    PercentOff(u64),
    FixedOff(u64),
    OverThreshold { threshold: u64, off: u64 },
}

impl Rule {
    pub fn apply(&self, cents: u64) -> u64 {
        match *self {
            Rule::PercentOff(p) => cents * (100 - p.min(100)) / 100,
            Rule::FixedOff(off) => cents.saturating_sub(off),
            Rule::OverThreshold { threshold, off } if cents >= threshold => cents - off,
            Rule::OverThreshold { .. } => cents,
        }
    }
}

pub fn final_price(cents: u64, rules: &[Rule]) -> u64 {
    rules.iter().fold(cents, |price, rule| rule.apply(price))
}

fn main() {
    let rules = vec![
        Rule::PercentOff(10),
        Rule::OverThreshold {
            threshold: 5_000,
            off: 1_000,
        },
        Rule::FixedOff(250),
    ];
    println!("{}", final_price(12_000, &rules));
    println!("{} bytes per rule, no allocation", size_of::<Rule>());
    println!("{rules:?}");
}
