use super::ownterm_tips;

#[test]
fn ownterm_tips_only_link_to_local_features() {
    let tips = ownterm_tips();
    assert!(!tips.is_empty());
    for tip in tips {
        assert!(tip.action.is_none());
        let link = tip.link.expect("tip must have documentation");
        let section = link
            .strip_prefix("https://github.com/lcajigasm/ownterm/blob/master/docs/usage.md#")
            .expect("tip must link to the OwnTerm usage guide");
        assert!(matches!(
            section,
            "provider" | "agent-tools" | "local-workflows"
        ));
    }
}
