//! Placeholder for secrets in `Debug` output

use std::fmt;

/// Stands for a secret value when formatting a type with [`fmt::Debug`]
pub struct Redacted;

/// Implement [`fmt::Debug`] for a struct, with [`Redacted`] in place of the content of
/// some optional fields. Does not compile if a field is missing from the lists.
macro_rules! debug_redacted {
    ($name:ident $(<$param:ident>)?, shown: [$($shown:ident),* $(,)?], secret: [$($secret:ident),* $(,)?]) => {
        impl $(<$param: std::fmt::Debug>)? std::fmt::Debug for $name $(<$param>)? {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                let Self { $($shown,)* $($secret,)* } = self;
                f.debug_struct(stringify!($name))
                    $(.field(stringify!($shown), $shown))*
                    $(.field(stringify!($secret), &$secret.as_ref().map(|_| $crate::util::Redacted)))*
                    .finish()
            }
        }
    };
}
pub(crate) use debug_redacted;

impl fmt::Debug for Redacted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}
