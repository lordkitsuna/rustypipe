//! Deserializers for YouTube's JSON

pub mod text;

mod map_result;
mod range;
mod vec_log_err;

pub use map_result::MapResult;
pub use range::Range;
pub use vec_log_err::VecSkipErrorWrap;
