use serde::Serialize;

#[derive(Serialize)]
pub struct ErrorBody {
    pub code: &'static str,
    pub message: String,
    pub request_id: String,
}

pub fn insufficient_stock(sku: &str, available: u32, request_id: &str) -> ErrorBody {
    ErrorBody {
        code: "insufficient_stock",
        message: format!("{sku}: {available} left in stock"),
        request_id: request_id.to_string(),
    }
}

fn main() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insufficient_stock_body() {
        let body = insufficient_stock("A-1", 3, "c65cdeae-eaf5-41f4-a2bc-635aeda359a6");
        insta::assert_json_snapshot!(body, { ".request_id" => "[request id]" });
    }
}
