use crate::feed::compare_semver;
use std::cmp::Ordering::{Equal, Greater, Less};

#[test]
fn revision_suffix_sorts_after_its_release() {
    assert_eq!(compare_semver("0.3.0-r1", "0.3.0"), Some(Greater));
    assert_eq!(compare_semver("0.3.0", "0.3.0-r1"), Some(Less));
    assert_eq!(compare_semver("0.3.0-r2", "0.3.0-r1"), Some(Greater));
    assert_eq!(compare_semver("0.3.0-r1", "0.3.0-r1"), Some(Equal));
    assert_eq!(compare_semver("0.3.0-r10", "0.3.0-r2"), Some(Greater));
    assert_eq!(compare_semver("v0.3.0-r1", "0.3.0"), Some(Greater));
}

#[test]
fn revision_suffix_stays_between_release_and_next_version() {
    assert_eq!(compare_semver("0.3.1", "0.3.0-r2"), Some(Greater));
    assert_eq!(compare_semver("0.3.0-r1", "0.4.0"), Some(Less));
    assert_eq!(compare_semver("0.3.0-r1", "0.3.0-rc1"), Some(Greater));
    assert_eq!(compare_semver("0.3.0-rc1", "0.3.0"), Some(Less));
    assert_eq!(compare_semver("0.3.0-rc1", "0.3.0-rc2"), Some(Less));
    assert_eq!(compare_semver("0.3.0-r01", "0.3.0-r1"), Some(Less));
}
