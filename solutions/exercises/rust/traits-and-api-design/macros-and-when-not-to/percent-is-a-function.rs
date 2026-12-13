use std::ops::{Div, Mul};

/// `part` as a percentage of `whole`, rounded down and capped at 100.
/// A whole of zero gives 0. Each argument is evaluated once, by the caller.
pub fn percent<T>(part: T, whole: T) -> T
where
    T: Copy + PartialOrd + Mul<Output = T> + Div<Output = T> + From<u8>,
{
    let (zero, hundred) = (T::from(0), T::from(100));
    if whole == zero {
        zero
    } else if part >= whole {
        hundred
    } else {
        part * hundred / whole
    }
}

/// Request counters for one reporting window.
#[derive(Debug, Default)]
pub struct Window {
    requests: u64,
    errors: u64,
    slow: u32,
    sampled: u32,
}

impl Window {
    pub fn record(&mut self, ok: bool, slow: bool) {
        self.requests += 1;
        self.sampled += 1;
        if !ok {
            self.errors += 1;
        }
        if slow {
            self.slow += 1;
        }
    }

    /// Returns the error count and starts counting again from zero.
    pub fn take_errors(&mut self) -> u64 {
        std::mem::take(&mut self.errors)
    }

    /// The report line sent at the end of each window. Resets the error count.
    pub fn report(&mut self) -> String {
        let errors = percent(self.take_errors(), self.requests);
        let slow = percent(self.slow, self.sampled);
        format!("errors {errors}%, slow {slow}%")
    }
}
