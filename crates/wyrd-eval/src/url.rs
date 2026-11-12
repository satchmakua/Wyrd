//! Absolute `http` / `https` URLs, parsed strictly.
//!
//! The broker decides whether a request may go to a host, and then a client makes the
//! request. If the two read a URL differently, the broker authorizes one host and the
//! client contacts another, which is how allowlists are usually bypassed
//! (`http://granted.example@evil.example/`, a backslash a lenient parser treats as a
//! slash). So a URL is parsed here once, into parts, by a grammar with no lenient
//! cases; the broker checks the parts, and the client is handed the URL *rebuilt from
//! those parts*. There is nothing left for a second parser to read differently.

use std::fmt;

/// An absolute `http` or `https` URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    /// Whether the scheme is `https`.
    pub https: bool,
    /// The host, lower-case: a DNS name, an IPv4 address, or a bracketed IPv6 address.
    pub host: String,
    /// The port, explicit or the scheme's default.
    pub port: u16,
    /// The path and query, beginning with `/`. The fragment is dropped: it is never
    /// sent.
    pub target: String,
}

/// Whether a host is written in the form a grant or a URL may name: a DNS name or IPv4
/// address in ASCII, or a bracketed IPv6 address.
#[must_use]
pub fn is_host(host: &str) -> bool {
    if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return !inner.is_empty()
            && inner
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.');
    }
    !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
}

/// Split `host` or `host:port` (the host possibly a bracketed IPv6 address) into its
/// host, lower-cased, and its port if one is written.
///
/// # Errors
///
/// Returns why the text is not a host with an optional port.
pub fn split_authority(authority: &str) -> Result<(String, Option<u16>), String> {
    let (host, port) = if authority.starts_with('[') {
        let end = authority
            .find(']')
            .ok_or("an IPv6 address must be closed with `]`")?;
        (&authority[..=end], &authority[end + 1..])
    } else {
        match authority.find(':') {
            Some(colon) => (&authority[..colon], &authority[colon..]),
            None => (authority, ""),
        }
    };
    if !is_host(host) {
        return Err(format!(
            "`{host}` is not a host name (letters, digits, `-`, `.`; a non-ASCII name \
             must be written in its ASCII form)"
        ));
    }
    let port = match port.strip_prefix(':') {
        None if port.is_empty() => None,
        Some(digits) if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) => {
            match digits.parse::<u16>() {
                Ok(port) if port > 0 => Some(port),
                _ => return Err(format!("`{digits}` is not a port (1-65535)")),
            }
        }
        _ => return Err(format!("`{port}` is not a port")),
    };
    Ok((host.to_ascii_lowercase(), port))
}

/// Characters no URL may contain: whitespace and control characters (a line break
/// would split a request), and the backslash lenient parsers read as a slash.
fn has_forbidden_characters(text: &str) -> bool {
    text.chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
}

/// The path and query of `rest` — what follows the authority — beginning with `/`,
/// with any fragment removed.
fn target_of(rest: &str) -> String {
    let rest = rest.split('#').next().unwrap_or_default();
    if rest.starts_with('/') {
        rest.to_string()
    } else {
        format!("/{rest}")
    }
}

impl Url {
    /// Parse an absolute URL.
    ///
    /// # Errors
    ///
    /// Returns why the text is not an absolute `http` or `https` URL this runtime
    /// will request.
    pub fn parse(text: &str) -> Result<Url, String> {
        if has_forbidden_characters(text) {
            return Err("a URL cannot contain spaces, control characters, or `\\`".into());
        }
        let (scheme, rest) = text
            .split_once("://")
            .ok_or("a URL must start with `http://` or `https://`")?;
        let https = match scheme.to_ascii_lowercase().as_str() {
            "https" => true,
            "http" => false,
            _ => {
                return Err(format!(
                    "`{scheme}` URLs are not supported, only http and https"
                ))
            }
        };
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, rest) = rest.split_at(end);
        if authority.contains('@') {
            return Err("credentials in a URL are not supported; send them in a header".into());
        }
        let (host, port) = split_authority(authority)?;
        Ok(Url {
            https,
            host,
            port: port.unwrap_or(if https { 443 } else { 80 }),
            target: target_of(rest),
        })
    }

    /// The URL a redirect's `Location` names, resolved against this one.
    ///
    /// # Errors
    ///
    /// Returns why the location is not somewhere this runtime will follow.
    pub fn join(&self, location: &str) -> Result<Url, String> {
        if has_forbidden_characters(location) {
            return Err("the location contains spaces, control characters, or `\\`".into());
        }
        let has_scheme = location.split_once(':').is_some_and(|(scheme, _)| {
            scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        });
        if has_scheme {
            return Url::parse(location);
        }
        if location.starts_with("//") {
            let scheme = if self.https { "https" } else { "http" };
            return Url::parse(&format!("{scheme}:{location}"));
        }
        let (path, query) = match self.target.split_once('?') {
            Some((path, query)) => (path, Some(query)),
            None => (self.target.as_str(), None),
        };
        let target = if location.starts_with('/') {
            target_of(location)
        } else if location.starts_with('?') {
            target_of(&format!("{path}{location}"))
        } else if location.is_empty() || location.starts_with('#') {
            match query {
                Some(query) => format!("{path}?{query}"),
                None => path.to_string(),
            }
        } else {
            // A relative path: replace everything after the last `/` of this path.
            let directory = &path[..=path.rfind('/').unwrap_or(0)];
            let merged = target_of(&format!("{directory}{location}"));
            match merged.split_once('?') {
                Some((path, query)) => format!("{}?{query}", without_dot_segments(path)),
                None => without_dot_segments(&merged),
            }
        };
        Ok(Url {
            target,
            ..self.clone()
        })
    }

    /// The host as a grant names it: `host`, or `host:port` when the port is not the
    /// scheme's default.
    #[must_use]
    pub fn authority(&self) -> String {
        if self.port == self.default_port() {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    /// Whether `other` is the same scheme, host, and port.
    #[must_use]
    pub fn same_origin(&self, other: &Url) -> bool {
        self.https == other.https && self.host == other.host && self.port == other.port
    }

    fn default_port(&self) -> u16 {
        if self.https {
            443
        } else {
            80
        }
    }
}

impl fmt::Display for Url {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let scheme = if self.https { "https" } else { "http" };
        write!(f, "{scheme}://{}{}", self.authority(), self.target)
    }
}

/// A path with its `.` and `..` segments resolved, as RFC 3986 §5.2.4 has it: `..`
/// never climbs above the root.
fn without_dot_segments(path: &str) -> String {
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/').skip(1) {
        match segment {
            "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }
    // A path ending in a dot segment names a directory, so it keeps its final `/`.
    let directory = path.ends_with("/.") || path.ends_with("/..");
    let mut out = format!("/{}", segments.join("/"));
    if directory && !out.ends_with('/') {
        out.push('/');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap_or_else(|why| panic!("`{text}` should parse: {why}"))
    }

    #[test]
    fn a_url_is_taken_apart_and_put_back_together() {
        let u = url("HTTPS://API.Example.com/v1/items?page=2#top");
        assert!(u.https);
        assert_eq!(u.host, "api.example.com");
        assert_eq!(u.port, 443);
        assert_eq!(u.target, "/v1/items?page=2");
        assert_eq!(u.to_string(), "https://api.example.com/v1/items?page=2");
        assert_eq!(
            url("http://localhost:8080").to_string(),
            "http://localhost:8080/"
        );
        assert_eq!(url("http://a.example?q=1").target, "/?q=1");
        assert_eq!(url("http://[::1]:9000/x").host, "[::1]");
        assert_eq!(url("http://a.example:80/").authority(), "a.example");
        assert_eq!(url("https://a.example:8443/").authority(), "a.example:8443");
    }

    #[test]
    fn the_shapes_that_fool_allowlists_are_refused() {
        // Each of these is read as one host by some parsers and another by others.
        // None is ambiguous here, because none is accepted.
        for text in [
            "http://granted.example@evil.example/",
            "http://granted.example:pw@evil.example/",
            "http://evil.example\\@granted.example/",
            "http://granted.example\\.evil.example/",
            "http://granted.example /",
            "http://granted.example\n.evil.example/",
            "http://granted.example%2f@evil.example/",
            "http://gränted.example/",
            "http:///path",
            "http://:80/",
            "http://a.example:99999/",
            "http://a.example:/",
            "http://[::1/",
            "ftp://a.example/",
            "file:///etc/passwd",
            "a.example/path",
            "//a.example/path",
        ] {
            assert!(Url::parse(text).is_err(), "`{text}` must not parse");
        }
    }

    #[test]
    fn a_fragment_that_looks_like_an_authority_is_only_a_fragment() {
        let u = url("http://evil.example#@granted.example/");
        assert_eq!(u.host, "evil.example");
        assert_eq!(u.to_string(), "http://evil.example/");
    }

    #[test]
    fn redirect_locations_resolve_against_the_request() {
        let base = url("https://a.example/dir/page?x=1");
        let to = |location: &str| base.join(location).unwrap().to_string();
        assert_eq!(to("https://b.example/z"), "https://b.example/z");
        assert_eq!(to("//c.example/z"), "https://c.example/z");
        assert_eq!(to("/root?y=2"), "https://a.example/root?y=2");
        assert_eq!(to("other"), "https://a.example/dir/other");
        assert_eq!(to("../up/x?q=1"), "https://a.example/up/x?q=1");
        assert_eq!(to("../../../x"), "https://a.example/x");
        assert_eq!(to("./"), "https://a.example/dir/");
        assert_eq!(to("?y=2"), "https://a.example/dir/page?y=2");
        assert_eq!(to(""), "https://a.example/dir/page?x=1");
        assert!(base.join("ftp://a.example/").is_err());
        assert!(base.join("/a b").is_err());
        assert!(base.join("https://u@b.example/").is_err());
    }

    #[test]
    fn origins_compare_scheme_host_and_port() {
        let a = url("https://a.example/x");
        assert!(a.same_origin(&url("https://a.example:443/y")));
        assert!(!a.same_origin(&url("http://a.example/x")));
        assert!(!a.same_origin(&url("https://a.example:8443/x")));
        assert!(!a.same_origin(&url("https://b.example/x")));
    }
}
