//! Deep links: a URI pattern registry that turns a URI into a navigation key.
//!
//! The pattern language is deliberately small:
//!
//! ```text
//! app://todos/{id}            scheme + host + one captured segment
//! app://todos/mine/{id}       literals and captures mix
//! https://example.com/search  host-only match, query captured as arguments
//! ```
//!
//! A capture is `{name}` and matches ONE non-empty segment; `*` is not supported on purpose (a
//! wildcard makes a mistyped pattern match everything). Query parameters are captured under their own
//! names, so `?id=7` fills `id` without appearing in the path.

use std::collections::HashMap;

use super::NavKey;

/// The captured values of a matched URI: path captures plus query parameters.
pub type DeepLinkArgs = HashMap<String, String>;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Segment {
    Literal(String),
    Capture(String),
}

/// A parsed pattern, ready to be matched against URIs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeepLinkPattern {
    scheme: Option<String>,
    host: Option<String>,
    segments: Vec<Segment>,
}

impl DeepLinkPattern {
    /// Parse `pattern`; `None` when a capture has no name or the pattern is empty.
    ///
    /// A pattern with no `://` matches on the path alone, which is what an application routing
    /// relative links ("todos/7") wants.
    pub fn parse(pattern: &str) -> Option<Self> {
        if pattern.is_empty() {
            return None;
        }
        let (scheme, host, path) = split_uri(pattern);
        let mut segments = Vec::new();
        for raw in path.split('/') {
            if raw.is_empty() {
                continue;
            }
            if let Some(name) = capture_name(raw) {
                segments.push(Segment::Capture(name));
            } else {
                segments.push(Segment::Literal(raw.to_owned()));
            }
        }
        Some(Self {
            scheme: scheme.map(str::to_owned),
            host: host.map(str::to_owned),
            segments,
        })
    }

    /// Match `uri`, returning its captures; `None` when it does not fit this pattern.
    ///
    /// Scheme and host, when the pattern declares them, must match exactly (case-insensitively); a
    /// pattern that omits them accepts any. Segment count must be equal: a shorter URI does not
    /// partially match.
    pub fn matches(&self, uri: &str) -> Option<DeepLinkArgs> {
        let (scheme, host, path) = split_uri(uri);
        if let Some(expected) = &self.scheme {
            if !scheme.is_some_and(|actual| actual.eq_ignore_ascii_case(expected)) {
                return None;
            }
        }
        if let Some(expected) = &self.host {
            if !host.is_some_and(|actual| actual.eq_ignore_ascii_case(expected)) {
                return None;
            }
        }
        let actual: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
        if actual.len() != self.segments.len() {
            return None;
        }
        let mut args = DeepLinkArgs::new();
        for (segment, value) in self.segments.iter().zip(actual) {
            match segment {
                Segment::Literal(expected) => {
                    if expected != value {
                        return None;
                    }
                }
                Segment::Capture(name) => {
                    args.insert(name.clone(), value.to_owned());
                }
            }
        }
        // Query parameters are flattened into the same map; a path capture wins on a name clash.
        if let Some((_, query)) = uri.split_once('?') {
            for pair in query.split('&') {
                let Some((name, value)) = pair.split_once('=') else {
                    continue;
                };
                args.entry(name.to_owned())
                    .or_insert_with(|| value.to_owned());
            }
        }
        Some(args)
    }
}

fn capture_name(segment: &str) -> Option<String> {
    let inner = segment.strip_prefix('{')?.strip_suffix('}')?;
    if inner.is_empty() || inner.contains('{') || inner.contains('}') {
        return None;
    }
    Some(inner.to_owned())
}

/// Split `uri` into `(scheme, host, path)`; a URI without `://` has no scheme or host.
fn split_uri(uri: &str) -> (Option<&str>, Option<&str>, &str) {
    let Some((header, rest)) = uri.split_once("://") else {
        return (None, None, uri.split('?').next().unwrap_or(uri));
    };
    let (host, path) = match rest.split_once('/') {
        Some((host, path)) => (Some(host), path),
        None => (Some(rest), ""),
    };
    // The query starts after the host when there is no path (`app://search?q=1`), so both parts
    // have to drop it rather than only the path.
    let host = host.map(|host| host.split('?').next().unwrap_or(host));
    let path = path.split('?').next().unwrap_or(path);
    (Some(header), host, path)
}

/// A URI pattern bound to the key it builds.
struct Route<K> {
    pattern: DeepLinkPattern,
    builder: Box<dyn Fn(&DeepLinkArgs) -> Option<K> + Send + Sync>,
}

/// An ordered registry of patterns; the FIRST match wins, so register specific patterns before
/// catch-alls.
pub struct DeepLinkRouter<K> {
    routes: Vec<Route<K>>,
}

impl<K: NavKey> DeepLinkRouter<K> {
    pub fn new() -> Self {
        Self { routes: Vec::new() }
    }

    /// Register `pattern`; `builder` turns the captures into a key, or `None` to decline the match
    /// (an unknown id, for instance) and let the next route try.
    pub fn route(
        mut self,
        pattern: &str,
        builder: impl Fn(&DeepLinkArgs) -> Option<K> + Send + Sync + 'static,
    ) -> Self {
        if let Some(pattern) = DeepLinkPattern::parse(pattern) {
            self.routes.push(Route {
                pattern,
                builder: Box::new(builder),
            });
        }
        self
    }

    /// Resolve `uri` to a key.
    pub fn resolve(&self, uri: &str) -> Option<K> {
        for route in &self.routes {
            if let Some(args) = route.pattern.matches(uri) {
                if let Some(key) = (route.builder)(&args) {
                    return Some(key);
                }
            }
        }
        None
    }
}

impl<K: NavKey> Default for DeepLinkRouter<K> {
    fn default() -> Self {
        Self::new()
    }
}

/// Resolve `uri` and push the result; `true` when a route matched.
///
/// Pushing (rather than replacing the stack) keeps the current screen underneath, which is what the
/// back key should return to after a link opened a detail screen.
pub fn handle_deep_link<K: NavKey>(
    stack: &super::NavBackStack<K>,
    router: &DeepLinkRouter<K>,
    uri: &str,
) -> bool {
    match router.resolve(uri) {
        Some(key) => {
            stack.push(key);
            true
        }
        None => false,
    }
}
