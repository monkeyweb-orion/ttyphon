## Summary

<!-- Briefly describe what this PR changes and why. -->

## Related Issue

<!-- Fixes #(issue) -->

## Checklist

- [ ] `cargo fmt --check` passes
- [ ] `cargo clippy --all-targets -- -D warnings` passes
- [ ] `cargo test` passes (with new unit tests where applicable)
- [ ] `make check-packaging` passes (if packaging/desktop assets were modified)
- [ ] Verified on both GPU and CPU (`--cpu`) renderers (if UI/rendering changed)
- [ ] Updated `src/i18n.rs` for all 5 locales (if UI strings were added/changed)
- [ ] Updated docs (`README.md`, `docs/`, `CHANGELOG.md`, manpage/completions) as needed
