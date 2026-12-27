//! Parser for Netscape cookie files

use crate::error::Error;

/// Parse cookies from a Netscape HTTP Cookie File and return a cookie header value
pub fn parse_netscape_cookies(cookies: &str, filter_domain: &str) -> Result<String, Error> {
    let mut res = cookies
        .lines()
        .enumerate()
        .map(|(line_n, line)| parse_netscape_cookie_line(line, line_n + 1, filter_domain))
        .try_fold(String::new(), |mut acc, itm| {
            if let Some((k, v)) = itm? {
                acc += k;
                acc.push('=');
                acc += v;
                acc += "; ";
            }
            Ok::<_, Error>(acc)
        })?;

    if !res.is_empty() {
        res.truncate(res.len() - 2);
    }
    Ok(res)
}

fn parse_netscape_cookie_line<'a>(
    line: &'a str,
    line_n: usize,
    filter_domain: &str,
) -> Result<Option<(&'a str, &'a str)>, Error> {
    // Keep the tabs: the last field (the value) may be empty
    let mut line = line.trim_matches([' ', '\r']);

    if let Some(s) = line.strip_prefix("#HttpOnly_") {
        line = s;
    } else if line.trim().is_empty() || line.starts_with('#') {
        return Ok(None);
    }

    let mkerr = || Error::Other(format!("line {line_n}: too few fields, expected 7").into());

    let mut cols = line.split('\t');
    let domain = cols.next().ok_or_else(mkerr)?;
    if domain != filter_domain {
        return Ok(None);
    }
    let include_subdomains = cols.next().ok_or_else(mkerr)?.eq_ignore_ascii_case("true");
    if !include_subdomains {
        return Ok(None);
    }
    let path = cols.next().ok_or_else(mkerr)?;
    if path != "/" {
        return Ok(None);
    }
    // skip secure, expire
    let name = cols.nth(2).ok_or_else(mkerr)?;
    let value = cols.next().ok_or_else(mkerr)?;

    if cols.next().is_some() {
        return Err(Error::Other(
            format!("line {line_n}: too many fields, expected 7").into(),
        ));
    }

    Ok(Some((name, value)))
}
