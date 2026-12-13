//! Pricing for the checkout service. It is moving into its own workspace crate,
//! `pricing`, so that the checkout and invoicing services can share it.

pub use money::Cents;
pub use quoting::{Line, Quote, QuoteError, quote};

mod money {
    /// An amount of money in cents.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    pub struct Cents(pub u64);

    pub(crate) fn percent_of(amount: Cents, percent: u64) -> Cents {
        Cents(amount.0 * percent / 100)
    }
}

mod discounts {
    use crate::money::{Cents, percent_of};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Discount {
        Percent(u64),
        Fixed(Cents),
    }

    pub(crate) fn parse_code(code: &str) -> Option<Discount> {
        match code {
            "SAVE10" => Some(Discount::Percent(10)),
            "FIVEOFF" => Some(Discount::Fixed(Cents(500))),
            _ => None,
        }
    }

    /// How much `discount` takes off `subtotal`, never more than the subtotal.
    pub(crate) fn amount_off(subtotal: Cents, discount: Discount) -> Cents {
        let off = match discount {
            Discount::Percent(p) => percent_of(subtotal, p),
            Discount::Fixed(c) => c,
        };
        Cents(off.0.min(subtotal.0))
    }
}

mod quoting {
    use crate::discounts::{amount_off, parse_code};
    use crate::money::Cents;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Line {
        pub unit_price: Cents,
        pub quantity: u32,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Quote {
        pub subtotal: Cents,
        pub discount: Cents,
        pub total: Cents,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum QuoteError {
        EmptyBasket,
        UnknownCode(String),
    }

    fn subtotal(lines: &[Line]) -> Cents {
        Cents(
            lines
                .iter()
                .map(|l| l.unit_price.0 * u64::from(l.quantity))
                .sum(),
        )
    }

    pub fn quote(lines: &[Line], code: Option<&str>) -> Result<Quote, QuoteError> {
        if lines.is_empty() {
            return Err(QuoteError::EmptyBasket);
        }
        let subtotal = subtotal(lines);
        let discount = match code {
            None => Cents(0),
            Some(code) => {
                let d =
                    parse_code(code).ok_or_else(|| QuoteError::UnknownCode(code.to_string()))?;
                amount_off(subtotal, d)
            }
        };
        Ok(Quote {
            subtotal,
            discount,
            total: Cents(subtotal.0 - discount.0),
        })
    }
}
