use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmptyRecord {
    pub as_of: String,
    pub server: String,
    pub interim_format_version: u32,
    pub transformation_version: u32,
    pub inputs_digest: String,
    pub left_out_resources: u64,
    pub left_out_values: u64,
}

impl EmptyRecord {
    pub fn parse(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    pub fn to_text(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self).map(|json| json + "\n")
    }
}
