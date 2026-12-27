//! Reading the answers of a server without trusting their size

use reqwest::Response;

use crate::error::{Error, ExtractionError};

/// Largest answer that is read, decompressed. The largest ones YouTube sends
/// (its player JavaScript) have a few MB.
const MAX_ANSWER_BYTES: usize = 64 * 1024 * 1024;

/// Read the body of a response as text. Fails if it is implausibly large, before
/// it fills the memory.
pub async fn read_text(response: Response) -> Result<String, Error> {
    read_text_up_to(response, MAX_ANSWER_BYTES).await
}

async fn read_text_up_to(mut response: Response, max_bytes: usize) -> Result<String, Error> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if body.len() + chunk.len() > max_bytes {
            return Err(Error::Extraction(ExtractionError::InvalidData(
                format!("the answer is larger than {max_bytes} bytes").into(),
            )));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8(body)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    /// The response of a local server that answers one request with `body`
    async fn response(body: &'static [u8]) -> Response {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let read = stream.read(&mut [0; 4096]).unwrap();
            assert_ne!(read, 0, "a request was sent");
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(body).unwrap();
        });
        let response = reqwest::Client::new().get(url).send().await.unwrap();
        server.join().unwrap();
        response
    }

    #[tokio::test]
    async fn too_large_answers_are_refused() {
        let text = read_text_up_to(response(b"12345").await, 5).await.unwrap();
        assert_eq!(text, "12345");
        let res = read_text_up_to(response(b"123456").await, 5).await;
        res.unwrap_err();
    }

    #[tokio::test]
    async fn invalid_utf8_is_replaced() {
        let text = read_text(response(b"a\xffb").await).await.unwrap();
        assert_eq!(text, "a\u{fffd}b");
    }
}
