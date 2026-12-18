use ink_core::LangResult;

// Native supervised sessions and the web worker enforce the same grant and
// checked entry. A source signature cannot add host effects.
pub(crate) fn pure_entry(policy: &crate::sandbox::Policy) -> LangResult<String> {
    policy.limits.validate()?;
    if policy.entries.len() != 1
        || !policy.channels.is_empty()
        || policy
            .entries
            .values()
            .any(|v| *v != crate::sandbox::Rights::default())
    {
        return Err("migration requires a single effect-free grant".into());
    }
    policy
        .entries
        .keys()
        .next()
        .cloned()
        .ok_or_else(|| "missing migration grant".into())
}

pub(crate) fn check_converter(
    report: &crate::sandbox::Report,
    entry: &str,
    expected: &str,
) -> LangResult<()> {
    if report.package_sha256 != expected
        || !report
            .entries
            .get(entry)
            .is_some_and(|e| e.kind == "fn" && e.requires == crate::sandbox::Rights::default())
    {
        return Err("expected a checked pure migration function".into());
    }
    Ok(())
}
