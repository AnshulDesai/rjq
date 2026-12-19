//! TOML input and output; a placeholder until the TOML module lands.

use crate::value::Value;

/// Every value in `text`, in order (YAML: one per document).
pub fn parse(text: &str) -> Result<Vec<Value>, String> {
    let _ = text;
    Err("toml support is not built yet".to_string())
}

/// Appends `v` in this format to `out`.
pub fn write(v: &Value, out: &mut String) -> Result<(), String> {
    let _ = (v, out);
    Err("toml support is not built yet".to_string())
}
