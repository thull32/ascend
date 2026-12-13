//! A builder whose `build` exists only once the required field is set.
use std::mem::size_of;

/// Marker: no recipient yet. Zero-sized.
pub struct Missing;
/// The recipient, once given.
pub struct To(String);

#[derive(Debug)]
pub struct Invoice {
    pub to: String,
    pub lines: Vec<(String, u64)>,
}

pub struct InvoiceBuilder<R> {
    to: R,
    lines: Vec<(String, u64)>,
}

impl InvoiceBuilder<Missing> {
    pub fn new() -> Self {
        InvoiceBuilder {
            to: Missing,
            lines: Vec::new(),
        }
    }
}

impl Default for InvoiceBuilder<Missing> {
    fn default() -> Self {
        Self::new()
    }
}

impl<R> InvoiceBuilder<R> {
    pub fn line(mut self, item: &str, cents: u64) -> Self {
        self.lines.push((item.to_string(), cents));
        self
    }

    pub fn to(self, address: &str) -> InvoiceBuilder<To> {
        InvoiceBuilder {
            to: To(address.to_string()),
            lines: self.lines,
        }
    }
}

impl InvoiceBuilder<To> {
    pub fn build(self) -> Invoice {
        Invoice {
            to: self.to.0,
            lines: self.lines,
        }
    }
}

fn main() {
    let invoice = InvoiceBuilder::new()
        .line("Pro plan, December", 1200)
        .to("billing@example.com")
        .build();
    println!("{invoice:?}");
    println!(
        "builder sizes: {} bytes without a recipient, {} with, {} for the Vec alone",
        size_of::<InvoiceBuilder<Missing>>(),
        size_of::<InvoiceBuilder<To>>(),
        size_of::<Vec<(String, u64)>>()
    );
}
