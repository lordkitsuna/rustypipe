//! YouTube's base64 variant

use data_encoding::DecodeError;

pub fn b64_encode<T: AsRef<[u8]>>(input: T) -> String {
    data_encoding::BASE64URL.encode(input.as_ref())
}

pub fn b64_decode<T: AsRef<[u8]>>(input: T) -> Result<Vec<u8>, DecodeError> {
    data_encoding::BASE64URL.decode(input.as_ref())
}
