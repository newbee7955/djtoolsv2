use super::*;
use dj_studio::records::Facets;

#[test]
fn page_only_authorizes_the_shown_versions() {
    let root = Path::new("A");
    let facets = Facets {
        space: "财务".into(),
        ..Default::default()
    };
    let mut page = EmbeddingPage::new(root, Some("m"), "流程", &facets, false);
    page.items = vec![(4, 1), (7, 3)];
    assert!(page.accepts(root, page.nonce, &[(7, 3)]));
    assert!(!page.accepts(root, page.nonce, &[]));
    assert!(!page.accepts(root, page.nonce, &[(7, 3), (7, 3)]));
    assert!(!page.accepts(root, page.nonce, &[(7, 4)]));
    assert!(!page.accepts(root, page.nonce.wrapping_add(1), &[(7, 3)]));
    assert!(!page.accepts(Path::new("B"), page.nonce, &[(7, 3)]));
    assert!(page.same_search(root, Some("m"), "流程", &facets, false));
    assert!(!page.same_search(root, Some("m"), "流程", &Facets::default(), false));
    assert!(!page.same_search(root, Some("m"), "流程", &facets, true));
    assert!(!page.same_search(root, Some("n"), "流程", &facets, false));
    page.ambiguous = true;
    assert!(!page.accepts(root, page.nonce, &[(4, 1), (7, 3)]));
    assert!(page.accepts(root, page.nonce, &[(7, 3)]));
    page.created -= std::time::Duration::from_secs(901);
    assert!(!page.accepts(root, page.nonce, &[(7, 3)]));
    assert!(!page.same_search(root, Some("m"), "流程", &facets, false));
}

#[test]
fn coverage_consent_is_specific_and_short_lived() {
    let scope = Facets {
        space: "财务".into(),
        ..Default::default()
    };
    let mut grant = FillGrant::new(Path::new("A"), "m", &scope, 2, [1; 32]);
    assert!(grant.matches(Path::new("A"), "m", grant.nonce, 2));
    assert!(!grant.matches(Path::new("B"), "m", grant.nonce, 2));
    assert!(!grant.matches(Path::new("A"), "m", grant.nonce, 3));
    assert!(!grant.matches(Path::new("A"), "n", grant.nonce, 2));
    assert!(!grant.matches(Path::new("A"), "m", grant.nonce.wrapping_add(1), 2));
    grant.created -= std::time::Duration::from_secs(301);
    assert!(!grant.matches(Path::new("A"), "m", grant.nonce, 2));
}
