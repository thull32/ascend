//! PATCH bodies: absent, null and present are three different requests.
use serde::{Deserialize, Deserializer};

#[derive(Debug, Deserialize)]
pub struct NaivePatch {
    pub reminder_hour: Option<Option<u8>>,
}

#[derive(Debug, Deserialize)]
pub struct ProfilePatch {
    #[serde(default, deserialize_with = "present")]
    pub reminder_hour: Option<Option<u8>>,
}

/// A field that is in the body, even as `null`, becomes `Some(..)`;
/// `#[serde(default)]` makes a missing one `None`.
fn present<'de, T, D>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

fn main() {
    for body in [
        r#"{}"#,
        r#"{"reminder_hour": null}"#,
        r#"{"reminder_hour": 7}"#,
    ] {
        let naive: NaivePatch = serde_json::from_str(body).unwrap();
        let fixed: ProfilePatch = serde_json::from_str(body).unwrap();
        println!(
            "{body:<26} naive: {:<12} fixed: {:?}",
            format!("{:?}", naive.reminder_hour),
            fixed.reminder_hour
        );
    }
}
