use super::*;

#[test]
fn each_verify_difference_is_a_warning() {
    let report: VerifyReport = serde_json::from_str(
        r#"{"stale":[],"differences":[
            {"table":"functions","name":"lsl","bundle":"\tll \"$@\"","sources":"\tls -l \"$@\"",
             "excerpt":{"bundle":"ll \"$@\"","sources":"ls -l \"$@\""}},
            {"table":"aliases","name":"extra","bundle":null,"sources":"print extra",
             "excerpt":{"bundle":"(none)","sources":"print extra"}}
        ]}"#,
    )
    .unwrap();
    let hint = Some("dot-zsh verify -v".to_string());
    assert_eq!(
        verify_warnings(&report.differences),
        [
            (
                "dot-zsh verify: functions lsl: bundle ll \"$@\", sources ls -l \"$@\"".to_string(),
                hint.clone()
            ),
            (
                "dot-zsh verify: aliases extra: bundle (none), sources print extra".to_string(),
                hint
            ),
        ]
    );
    assert!(verify_warnings(&[]).is_empty());
}

#[test]
fn bundle_targets_are_read_from_dot_zsh_json() {
    let targets: Vec<BundleTarget> = serde_json::from_str(
        r#"[{"name":"zshrc","path":"/r/.cache/zsh/build/zshrc.zsh","changed":true,
             "inlined":3,"folded":1,"deferred":2,"warnings":["alias ll: not expanded"],
             "skipped":[],"system":true,"refreshed":["/h/.zcompdump"]}]"#,
    )
    .unwrap();
    let [target] = targets.as_slice() else {
        panic!("one target expected");
    };
    assert_eq!(target.path, Path::new("/r/.cache/zsh/build/zshrc.zsh"));
    assert!(target.changed);
    assert_eq!(target.warnings, ["alias ll: not expanded"]);
    assert_eq!(target.refreshed, [PathBuf::from("/h/.zcompdump")]);
}
