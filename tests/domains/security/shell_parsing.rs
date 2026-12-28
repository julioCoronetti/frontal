use frontal::core::security::{split_shell_segments, tokenize_words};

#[test]
fn split_shell_segments_handles_escapes_and_quotes() {
    assert_eq!(split_shell_segments(r"echo \; rm"), vec![r"echo \; rm"]);
    assert_eq!(split_shell_segments(r"echo \\; rm"), vec![r"echo \\", "rm"]);
    assert_eq!(
        split_shell_segments(r"echo '\'; rm"),
        vec![r"echo '\'", "rm"]
    );
    assert_eq!(split_shell_segments(r"a\;b"), vec![r"a\;b"]);
    assert_eq!(split_shell_segments(r"\;a"), vec![r"\;a"]);
    assert_eq!(split_shell_segments(r"echo \"), vec![r"echo \"]);

    assert_eq!(split_shell_segments("echo 'a;b'"), vec!["echo 'a;b'"]);
    assert_eq!(split_shell_segments(r#"echo "a;b""#), vec![r#"echo "a;b""#]);
    assert_eq!(split_shell_segments("echo 'a'; rm"), vec!["echo 'a'", "rm"]);
    assert_eq!(
        split_shell_segments(r#"echo "a"; rm"#),
        vec![r#"echo "a""#, "rm"]
    );
    assert_eq!(
        split_shell_segments(r#"echo "'a;b'""#),
        vec![r#"echo "'a;b'""#]
    );
    assert_eq!(
        split_shell_segments(r#"echo '"a;b"'"#),
        vec![r#"echo '"a;b"'"#]
    );
}

#[test]
fn split_shell_segments_handles_compound_operators_redirections_and_utf8() {
    assert_eq!(split_shell_segments("a && b"), vec!["a", "b"]);
    assert_eq!(split_shell_segments("ab && c"), vec!["ab", "c"]);
    assert_eq!(split_shell_segments("a || b"), vec!["a", "b"]);
    assert_eq!(
        split_shell_segments("a; b | c\nd & e"),
        vec!["a", "b", "c", "d", "e"]
    );
    assert_eq!(split_shell_segments("a&&>b"), vec!["a", ">b"]);
    assert_eq!(split_shell_segments("&&b"), vec!["b"]);
    assert_eq!(split_shell_segments("é&&b"), vec!["é", "b"]);
    assert_eq!(split_shell_segments("ab;c"), vec!["ab", "c"]);

    assert_eq!(split_shell_segments("echo hi 2>&1"), vec!["echo hi 2>&1"]);
    assert_eq!(split_shell_segments("echo hi <&3"), vec!["echo hi <&3"]);
    assert_eq!(split_shell_segments("echo hi &>out"), vec!["echo hi &>out"]);
    assert_eq!(split_shell_segments("echo hi &<in"), vec!["echo hi &<in"]);
    assert_eq!(split_shell_segments("& echo"), vec!["echo"]);
    assert_eq!(split_shell_segments("echo hi &"), vec!["echo hi"]);
    assert_eq!(split_shell_segments(";; a ; ; b ;;"), vec!["a", "b"]);
}

#[test]
fn tokenize_words_handles_escapes_quotes_and_trailing_backslash() {
    assert_eq!(tokenize_words(r"echo a\ b"), vec!["echo", "a b"]);
    assert_eq!(tokenize_words(r"echo 'a\ b'"), vec!["echo", r"a\ b"]);
    assert_eq!(tokenize_words(r#"echo "a\"b""#), vec!["echo", r#"a"b"#]);
    assert_eq!(tokenize_words(r#"echo "a\ b""#), vec!["echo", r"a\ b"]);
    assert_eq!(tokenize_words(r"echo \"), vec!["echo", r"\"]);
    assert_eq!(tokenize_words("   "), Vec::<String>::new());
}
