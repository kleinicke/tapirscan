//! A web address or any other URI: the text is the address itself.

use super::{Fields, invalid};
use crate::Result;

pub(super) fn build(f: &Fields) -> Result<String> {
    f.check("url", &["url"], &[])?;
    let url = f.require("url")?;
    if let Some(c) = url
        .chars()
        .find(|c| !c.is_ascii() || c.is_ascii_control() || " \"<>\\^`{|}".contains(*c))
    {
        return invalid(format!(
            "`url` has the character {c:?}, which a URL must percent-encode"
        ));
    }
    let Some((scheme, rest)) = url.split_once(':') else {
        return invalid("`url` needs a scheme such as https:");
    };
    let scheme_ok = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b));
    if !scheme_ok {
        return invalid(format!("`url` has an invalid scheme `{scheme}`"));
    }
    if rest.is_empty() {
        return invalid("`url` has nothing after the scheme");
    }
    // `example.com:8080` and `localhost:3000/x` read as a scheme and a path but
    // are a host and a port; a scheme with a dot needs `//`, and a short
    // number after the colon is only a phone-style number for known schemes.
    if scheme.contains('.') && !rest.starts_with("//") {
        return invalid(format!(
            "`url` looks like a host and port (`{scheme}:`), not a URL: write \
             https://{url}"
        ));
    }
    let first = rest.split(['/', '?', '#']).next().unwrap_or("");
    let port_like = (1..=5).contains(&first.len()) && first.bytes().all(|b| b.is_ascii_digit());
    let numeric_scheme = ["tel", "sms", "smsto", "mms", "mmsto", "fax", "callto"]
        .iter()
        .any(|s| scheme.eq_ignore_ascii_case(s));
    if port_like && !numeric_scheme {
        return invalid(format!(
            "`url` looks like a host and port (`{scheme}:{first}`), not a URL: write \
             https://{url}"
        ));
    }
    if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
        let host = rest.strip_prefix("//").map_or("", |r| {
            let authority = r.split(['/', '?', '#']).next().unwrap_or("");
            authority.rsplit('@').next().unwrap_or("")
        });
        if host.is_empty() || host.starts_with(':') {
            return invalid(format!("`url` needs a host after {scheme}://"));
        }
    }
    Ok(url.to_owned())
}
