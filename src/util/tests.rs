use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;
use std::str::FromStr;

use once_cell::sync::Lazy;
use path_macro::path;
use rstest::rstest;

use super::*;
use crate::param::{Country, Language};

/// Get the path of the `testfiles` directory
pub static TESTFILES: Lazy<PathBuf> =
    Lazy::new(|| path!(env!("CARGO_MANIFEST_DIR") / "testfiles"));

#[rstest]
#[case("1.000", 1000)]
#[case("4 Hello World 2", 42)]
fn t_parse_num(#[case] string: &str, #[case] expect: u32) {
    let n = parse_numeric::<u32>(string).unwrap();
    assert_eq!(n, expect);
}

#[rstest]
#[case("15.03.2022", vec![15, 3, 2022])]
#[case("4 Hello World 2", vec![4, 2])]
#[case("最后更新时间：2020年1月3日", vec![2020, 1, 3])]
fn t_parse_numeric_vec(#[case] string: &str, #[case] expect: Vec<u32>) {
    let n = parse_numeric_vec::<u32>(string);
    assert_eq!(n, expect);
}

#[rstest]
#[case("0:49", Some(49))]
#[case("bla 2:02 h3llo w0rld", Some(122))]
#[case("18:22", Some(1102))]
#[case("1:48:18", Some(6498))]
#[case("102:12:39", Some(367_959))]
#[case("42", None)]
#[case("9999999:00:00", None)]
#[case("99999999999:00:00", None)]
fn t_parse_video_length(#[case] text: &str, #[case] expect: Option<u32>) {
    let n = parse_video_length(text);
    assert_eq!(n, expect);
}

#[rstest]
#[case(0, 800, 1500)]
#[case(1, 2400, 4500)]
#[case(2, 7200, 13500)]
#[case(100, 60000, 60000)]
fn t_retry_delay(#[case] n: u32, #[case] expect_min: u32, #[case] expect_max: u32) {
    let res = retry_delay(n, 1000, 60000, 3);
    assert!(
        res >= expect_min && res <= expect_max,
        "res: {res} not within {expect_min} and {expect_max}"
    );
}

#[rstest]
#[case(10, 5, 2)]
#[case(11, 5, 3)]
#[case(0, 5, 0)]
#[case(10, 0, 0)]
fn t_div_ceil(#[case] a: u32, #[case] b: u32, #[case] expect: u32) {
    assert_eq!(div_ceil(a, b), expect);
}

#[test]
fn t_vec_try_remove() {
    let mut v = vec![1, 2, 3];
    assert_eq!(TryRemove::try_remove(&mut v, 0).unwrap(), 1);
    assert_eq!(TryRemove::try_remove(&mut v, 1).unwrap(), 3);
    assert_eq!(TryRemove::try_remove(&mut v, 1), None);
}

#[test]
fn t_vec_try_swap_remove() {
    let mut v = vec![1, 2, 3];
    assert_eq!(v.try_swap_remove(0).unwrap(), 1);
    assert_eq!(v.try_swap_remove(1).unwrap(), 2);
    assert_eq!(v.try_swap_remove(1), None);
}

#[rstest]
#[case(
    "https://www.youtube.com/redirect?event=video_description&redir_token=QUFFLUhqbXFjbjZ6bWdHc1VFLVNBN1NiRGR1QmRuR0lGZ3xBQ3Jtc0trcG1fWHpRNlE2eGNER0ZGczFlZXM5ZlctZzFSbl8wcHdieTlTb1ktSUc5OTZxVDVQamcxdS0yRjJJelFWTGdOS09nUk8xRExqbWhOSG5MTm83WG1QQzJqZTJuT2d6cGp0cEZTWmdsal80ODk0WkNESQ&q=http%3A%2F%2Fincompetech.com%2Fmusic%2Froyalty-free%2F&v=86YLFOog4GM",
    "http://incompetech.com/music/royalty-free/",
)]
#[case("https://www.gnu.org", "https://www.gnu.org/")]
#[case(
    "https://www.youtube.com/watch?v=Rp2V7d69hyM",
    "https://www.youtube.com/watch?v=Rp2V7d69hyM"
)]
#[case(
    "https://www.youtube.com/redirect?event=product_shelf&redir_token=QUFFLUhqbDVUMUF3SndkcDFJbzMxYkNIMDRWSzRVQU84QXxBQ3Jtc0tsQWdpaUlaMzFUQmQwSGYwR3dDRDhHWld1bFFtUmlmMng0MmxtN19iVW1EeV9oSk1Xb1VlQ1UyT2xUOWhPdUZvVEZ6UWE4Unlia3pwZXhpUmd4RVg4eWZtcHFId2RJVkMyMUFIMDhiUVUzc2x6ZVNxbw&q=https%3A%2F%2Flttstore.com%2F%3Futm_medium%3Dproduct_shelf%26utm_source%3Dyoutube%26utm_content%3DYT-AERwsnLS3vZeiqL7_mR16DPg7FPBWvP7OW-zX2M1UIPlexPS8-gpk-2c3epSZ8lJ5NYbLof0MXDKhRLCSyfOn9BYJrcG8YtpTA9VU2VXUVhhl9AKi87G_-vFhj6jcGN1CWcYYvmZYbIqA93kwkeFuUh46ntDZR1Y8p5WygwVlhfxy_BZiNbzkWw%253D&v=nFDBxBUfE74",
    "https://lttstore.com/",
)]
fn t_sanitize_yt_url(#[case] url: &str, #[case] expect: &str) {
    let res = sanitize_yt_url(url);
    assert_eq!(res, expect);
}

#[rstest]
#[case(
    Language::Iw,
    "\u{200f}\u{202b}3.36M\u{200f}\u{202c}\u{200f} \u{200f}מנויים\u{200f}",
    3_360_000
)]
#[case(Language::As, "১ জন গ্ৰাহক", 1)]
#[case(Language::Ru, "Зрителей, ожидающих начала трансляции: 6", 6)]
#[case(Language::Si, "වාදන මි4.6ක්", 4_600_000)]
#[case(Language::As, "3.7 শঃ কোঃ বাৰ প্লে’ কৰা হৈছে", 370_000)]
#[case(Language::Bs, "3,3 mlrd. pregleda", 3_300_000_000)]
#[case(Language::It, "3,73 Mio di iscritti", 3_730_000)]
fn t_parse_large_numstr(#[case] lang: Language, #[case] string: &str, #[case] expect: u64) {
    let res = parse_large_numstr::<u64>(string, lang).unwrap();
    assert_eq!(res, expect);
}

#[test]
fn t_parse_large_numstr_samples() {
    let json_path = path!(*TESTFILES / "dict" / "large_number_samples.json");
    let json_file = File::open(json_path).unwrap();
    let number_samples: BTreeMap<Language, BTreeMap<String, u64>> =
        serde_json::from_reader(BufReader::new(json_file)).unwrap();

    for (lang, entry) in &number_samples {
        for (txt, expect) in entry {
            testcase_parse_large_numstr(txt, *lang, *expect);
        }
    }
}

fn testcase_parse_large_numstr(string: &str, lang: Language, expect: u64) {
    // Round the expected number to the amount of significant digits included
    // in the string.
    let rounded = {
        let n_significant_d = string.chars().filter(char::is_ascii_digit).count();
        if n_significant_d == 0 {
            expect
        } else {
            let mag = (expect as f64).log10().floor();
            let factor = 10_u64.pow(1 + mag as u32 - n_significant_d as u32);
            (((expect as f64) / factor as f64).floor() as u64) * factor
        }
    };

    let emsg = format!("{string} (lang: {lang}, exact: {expect})");

    let res = parse_large_numstr::<u64>(string, lang).expect(&emsg);
    assert_eq!(res, rounded, "{emsg}");
}

#[test]
fn split_char() {
    let teststr = "abc今天更新def";
    let res = SplitTokens::new(teststr, true).collect::<Vec<_>>();
    assert_eq!(res.len(), 10);
    let res_str = res.into_iter().collect::<String>();
    assert_eq!(res_str, teststr);
}

#[test]
fn split_words() {
    let teststr = "abc 今天更新 ghi";
    let res = SplitTokens::new(teststr, false).collect::<Vec<_>>();
    assert_eq!(res.len(), 3);
    let res_str = res.join(" ");
    assert_eq!(res_str, teststr);
}

#[rstest]
#[case("en", Some(Language::En))]
#[case("en-GB", Some(Language::EnGb))]
#[case("en-US", Some(Language::En))]
#[case("en-ZZ", Some(Language::En))]
#[case("xy", None)]
#[case("xy-ZZ", None)]
fn parse_language(#[case] s: &str, #[case] expect: Option<Language>) {
    let res = Language::from_str(s).ok();
    assert_eq!(res, expect);
}

#[test]
fn parse_language_error() {
    let err = Language::from_str("xy-ZZ").unwrap_err();
    assert_eq!(err.to_string(), "error: could not parse language `xy-ZZ`");
}

#[rstest]
#[case("United States", Some(Country::Us))]
#[case("Zimbabwe", Some(Country::Zw))]
#[case("foobar", None)]
fn t_country_from_name(#[case] name: &str, #[case] expect: Option<Country>) {
    let res = country_from_name(name);
    assert_eq!(res, expect);
}

#[test]
fn t_parse_netscape_cookies() {
    let cookies = r#"# Netscape HTTP Cookie File
# http://curl.haxx.se/rfc/cookie_spec.html
# This is a generated file! Do not edit.

# Domain	Subdomain	Path	Secure	Expire	Name	Value
.www.youtube.com	TRUE	/	FALSE	1769704561	yt-dev.storage-integrity	true
.youtube.com	TRUE	/	TRUE	1763481937	SOCS	Abcdefg
.youtube.com	TRUE	/	TRUE	1744905937	__Secure-BUCKET	IE7E
"#;
    let filter_domain = ".youtube.com";
    let parsed = parse_netscape_cookies(cookies, filter_domain).unwrap();
    assert_eq!(&parsed, "SOCS=Abcdefg; __Secure-BUCKET=IE7E");

    let cookies_empty_value =
        ".youtube.com\tTRUE\t/\tTRUE\t0\tEMPTY\t\n.youtube.com\tTRUE\t/\tTRUE\t0\tSOCS\tAbcdefg\r\n";
    let parsed = parse_netscape_cookies(cookies_empty_value, filter_domain).unwrap();
    assert_eq!(&parsed, "EMPTY=; SOCS=Abcdefg");

    let cookies_too_few_cols = r#".youtube.com	TRUE	/	TRUE	1763481937	SOCS"#;
    let cookies_too_many_cols = r#".youtube.com	TRUE	/	TRUE	1763481937	SOCS	Abcdefg	foo"#;
    assert_eq!(
        parse_netscape_cookies(cookies_too_few_cols, filter_domain)
            .unwrap_err()
            .to_string(),
        "error: line 1: too few fields, expected 7"
    );
    assert_eq!(
        parse_netscape_cookies(cookies_too_many_cols, filter_domain)
            .unwrap_err()
            .to_string(),
        "error: line 1: too many fields, expected 7"
    );
}

#[test]
fn t_url_to_params_error() {
    let err = url_to_params("no url?sig=secret").unwrap_err().to_string();
    assert!(!err.contains("secret"), "error repeats the url: {err}");
}
