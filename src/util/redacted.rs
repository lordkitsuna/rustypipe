//! Placeholder for secrets in `Debug` output

use std::fmt;

/// Stands for a secret value when formatting a type with [`fmt::Debug`]
pub struct Redacted;

impl fmt::Debug for Redacted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}
