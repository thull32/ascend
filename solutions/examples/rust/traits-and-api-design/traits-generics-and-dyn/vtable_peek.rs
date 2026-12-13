// aux: reads the words of a vtable behind a &dyn Rule (rustc's current layout, which is not a stable guarantee)
use std::mem::size_of;

pub trait Rule {
    fn apply(&self, cents: u64) -> u64;
    fn name(&self) -> &'static str;
}

pub struct Tiered {
    pub thresholds: Vec<u64>,
    pub percent: u64,
}

impl Rule for Tiered {
    fn apply(&self, cents: u64) -> u64 {
        if self.thresholds.iter().any(|&t| cents >= t) {
            cents * (100 - self.percent) / 100
        } else {
            cents
        }
    }
    fn name(&self) -> &'static str {
        "tiered"
    }
}

fn main() {
    let rule = Tiered {
        thresholds: vec![10_000],
        percent: 5,
    };
    let object: &dyn Rule = &rule;
    // SAFETY: on rustc 1.98 a `&dyn Trait` is two words, data then vtable.
    let (data, vtable): (*const (), *const usize) = unsafe { std::mem::transmute(object) };
    // SAFETY: this vtable has the three header words plus one per method.
    let words = unsafe { std::slice::from_raw_parts(vtable, 5) };
    let apply: fn(&Tiered, u64) -> u64 = <Tiered as Rule>::apply;
    let name: fn(&Tiered) -> &'static str = <Tiered as Rule>::name;
    println!(
        "data pointer is &rule:      {}",
        data == (&rule as *const Tiered).cast()
    );
    println!("word 0, drop glue present:  {}", words[0] != 0);
    println!(
        "word 1, size:               {} (size_of::<Tiered>() = {})",
        words[1],
        size_of::<Tiered>()
    );
    println!("word 2, align:              {}", words[2]);
    println!("word 3 is Tiered::apply:    {}", words[3] == apply as usize);
    println!("word 4 is Tiered::name:     {}", words[4] == name as usize);
}
