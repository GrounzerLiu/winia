//! Language tags: the supported subset, the qualifier search order, and the direction a locale implies.

use unic_langid::LanguageIdentifier;

use crate::layout::LayoutDirection;

/// The tag used for `values/strings.ftl`, the resources of the default locale.
pub(crate) const DEFAULT_TAG: &str = "";

/// Parse a tag into the subset this layer supports: `language[-Script][-REGION]`.
///
/// `LanguageIdentifier` drops variants and extensions it does not model, which is what the design
/// documents: `zh-Hans-CN-x-foo` matches as `zh-Hans-CN` rather than being rejected.
pub(crate) fn parse_tag(tag: &str) -> Option<LanguageIdentifier> {
    // Extensions and private-use subtags are outside the subset this layer matches on, and
    // `LanguageIdentifier` refuses them outright. Cut at the first singleton (a one-character
    // subtag such as `x` or `u`) and parse what is left.
    let base = strip_extensions(tag);
    base.parse().ok()
}

fn strip_extensions(tag: &str) -> &str {
    let mut end = tag.len();
    let mut offset = 0;
    for part in tag.split('-') {
        if part.len() == 1 {
            end = offset;
            break;
        }
        offset += part.len() + 1;
    }
    tag[..end].trim_end_matches('-')
}

/// The qualifier strings to try for one locale, most specific first.
///
/// `zh-Hans-CN` yields `zh-Hans-CN`, `zh-Hans`, `zh` — the order the design document fixes.
pub(crate) fn candidates(locale: &LanguageIdentifier) -> Vec<String> {
    let language = locale.language.to_string();
    let script = locale.script.map(|script| script.to_string());
    let region = locale.region.map(|region| region.to_string());
    let mut out = Vec::with_capacity(3);
    match (script, region) {
        (Some(script), Some(region)) => {
            out.push(format!("{language}-{script}-{region}"));
            out.push(format!("{language}-{script}"));
        }
        (Some(script), None) => out.push(format!("{language}-{script}")),
        (None, Some(region)) => out.push(format!("{language}-{region}")),
        (None, None) => {}
    }
    out.push(language);
    out
}

/// The writing direction a locale implies.
pub(crate) fn direction_of(locale: &LanguageIdentifier) -> LayoutDirection {
    match locale.language.as_str() {
        "ar" | "ckb" | "dv" | "fa" | "he" | "ps" | "sd" | "ug" | "ur" | "yi" => {
            LayoutDirection::Rtl
        }
        _ => LayoutDirection::Ltr,
    }
}
