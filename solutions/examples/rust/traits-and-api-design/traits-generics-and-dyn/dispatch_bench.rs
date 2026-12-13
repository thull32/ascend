// aux: the cost of static vs dynamic dispatch: 10,000 rules applied to one price, best of 7 rounds of 200
use std::hint::black_box;
use std::time::Instant;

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

pub enum AnyRule {
    PercentOff(PercentOff),
    FixedOff(FixedOff),
}

impl AnyRule {
    fn apply(&self, cents: u64) -> u64 {
        match self {
            AnyRule::PercentOff(r) => r.apply(cents),
            AnyRule::FixedOff(r) => r.apply(cents),
        }
    }
}

fn total_generic<R: Rule>(rules: &[R], cents: u64) -> u64 {
    rules.iter().map(|r| r.apply(cents)).sum()
}

#[inline(never)]
fn apply_not_inlined(rule: &PercentOff, cents: u64) -> u64 {
    rule.apply(cents)
}

fn total_direct_call(rules: &[PercentOff], cents: u64) -> u64 {
    rules.iter().map(|r| apply_not_inlined(r, cents)).sum()
}

fn total_refs(rules: &[&dyn Rule], cents: u64) -> u64 {
    rules.iter().map(|r| r.apply(cents)).sum()
}

fn total_boxed(rules: &[Box<dyn Rule>], cents: u64) -> u64 {
    rules.iter().map(|r| r.apply(cents)).sum()
}

fn total_enum(rules: &[AnyRule], cents: u64) -> u64 {
    rules.iter().map(|r| r.apply(cents)).sum()
}

fn time(label: &str, n: usize, mut f: impl FnMut() -> u64) {
    let rounds = 200;
    let mut best = f64::MAX;
    for _ in 0..7 {
        let start = Instant::now();
        for _ in 0..rounds {
            black_box(f());
        }
        best = best.min(start.elapsed().as_secs_f64());
    }
    println!(
        "{label:<44} {:>5.2} ns per rule",
        best * 1e9 / (rounds * n) as f64
    );
}

fn main() {
    const N: usize = 10_000;
    let percent: Vec<PercentOff> = (0..N as u64).map(|i| PercentOff(i % 50)).collect();
    let refs: Vec<&dyn Rule> = percent.iter().map(|r| r as &dyn Rule).collect();
    let boxed: Vec<Box<dyn Rule>> = (0..N as u64)
        .map(|i| Box::new(PercentOff(i % 50)) as Box<dyn Rule>)
        .collect();
    let mixed: Vec<Box<dyn Rule>> = (0..N as u64)
        .map(|i| -> Box<dyn Rule> {
            if i % 2 == 0 {
                Box::new(PercentOff(i % 50))
            } else {
                Box::new(FixedOff(i))
            }
        })
        .collect();
    let mixed_enum: Vec<AnyRule> = (0..N as u64)
        .map(|i| {
            if i % 2 == 0 {
                AnyRule::PercentOff(PercentOff(i % 50))
            } else {
                AnyRule::FixedOff(FixedOff(i))
            }
        })
        .collect();
    let cents = 12_000;

    time("generic over &[PercentOff], inlined", N, || {
        total_generic(black_box(&percent), cents)
    });
    time("direct call, inlining forbidden", N, || {
        total_direct_call(black_box(&percent), cents)
    });
    time("&[&dyn Rule] into the same Vec", N, || {
        total_refs(black_box(&refs), cents)
    });
    time("&[Box<dyn Rule>], one type", N, || {
        total_boxed(black_box(&boxed), cents)
    });
    time("&[Box<dyn Rule>], two types alternating", N, || {
        total_boxed(black_box(&mixed), cents)
    });
    time("&[AnyRule] enum, two types alternating", N, || {
        total_enum(black_box(&mixed_enum), cents)
    });
}
