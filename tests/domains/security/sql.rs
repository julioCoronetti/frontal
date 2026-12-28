use frontal::core::security::{check_sql_statement, is_likely_sql, RiskCategory};

#[test]
fn check_sql_drop_variants_if_exists_and_target_extraction() {
    assert!(check_sql_statement("").is_none());
    assert!(check_sql_statement("DROP").is_none());
    assert!(check_sql_statement("SELECT DROP").is_none());
    assert!(check_sql_statement("DROP INDEX idx_users").is_none());

    let drop_bare = check_sql_statement("DROP TABLE").expect("two-token drop table");
    assert_eq!(drop_bare.category, RiskCategory::DestructiveSql);
    assert_eq!(drop_bare.target, "database entity");

    let drop_table = check_sql_statement("DROP TABLE users").expect("drop table users");
    assert_eq!(drop_table.target, "users");

    let drop_db = check_sql_statement("DROP DATABASE prod").expect("drop database");
    assert_eq!(drop_db.target, "prod");

    let drop_schema = check_sql_statement("DROP SCHEMA analytics").expect("drop schema");
    assert_eq!(drop_schema.target, "analytics");

    let drop_view = check_sql_statement("DROP VIEW v_active").expect("drop view");
    assert_eq!(drop_view.target, "v_active");

    let drop_if_exists =
        check_sql_statement("DROP TABLE IF EXISTS users").expect("drop table if exists");
    assert_eq!(drop_if_exists.target, "users");

    let drop_later = check_sql_statement("SELECT 1; SELECT 2; DROP TABLE IF EXISTS orders")
        .expect("drop after prior tokens");
    assert_eq!(drop_later.target, "orders");

    let drop_only_if = check_sql_statement("DROP TABLE IF orphan").expect("drop with only IF");
    assert_eq!(drop_only_if.target, "IF");

    let drop_only_exists =
        check_sql_statement("DROP TABLE foo EXISTS bar").expect("drop with only EXISTS");
    assert_eq!(drop_only_exists.target, "foo");
}

#[test]
fn check_sql_truncate_variants_and_bounds() {
    assert!(check_sql_statement("TRUNCATE").is_none());
    assert!(check_sql_statement("SELECT TRUNCATE").is_none());

    let trunc_bare_table = check_sql_statement("TRUNCATE TABLE").expect("two-token truncate table");
    assert_eq!(trunc_bare_table.category, RiskCategory::DestructiveSql);
    assert_eq!(trunc_bare_table.target, "TABLE");

    let trunc_table = check_sql_statement("TRUNCATE TABLE users").expect("truncate table users");
    assert_eq!(trunc_table.target, "users");

    let trunc_later =
        check_sql_statement("SELECT a b; TRUNCATE TABLE users").expect("truncate at offset 3");
    assert_eq!(trunc_later.target, "users");

    let trunc_direct = check_sql_statement("TRUNCATE users").expect("two-token truncate users");
    assert_eq!(trunc_direct.target, "users");

    let trunc_cascade =
        check_sql_statement("TRUNCATE users CASCADE").expect("truncate direct with cascade");
    assert_eq!(trunc_cascade.target, "users");
}

#[test]
fn sql_tokenizer_handles_comments_quotes_and_qualified_identifiers() {
    assert!(is_likely_sql("SELECT 1"));
    assert!(is_likely_sql("DROP TABLE users"));
    assert!(!is_likely_sql("echo hello"));

    assert!(check_sql_statement("-- DROP TABLE users\nSELECT 1").is_none());
    assert!(check_sql_statement("-- DROP TABLE users").is_none());
    assert!(check_sql_statement("# DROP TABLE users").is_none());
    assert!(check_sql_statement("SELECT 1 -").is_none());
    assert!(check_sql_statement("/* foo / DROP TABLE users */ SELECT 1").is_none());
    assert!(check_sql_statement("/* unterminated *").is_none());
    assert!(check_sql_statement("SELECT 'DROP TABLE users'").is_none());

    let after_dash_comment =
        check_sql_statement("-- safe\nDROP TABLE users").expect("statement after -- comment");
    assert_eq!(after_dash_comment.target, "users");

    let after_hash_newline =
        check_sql_statement("#\nDROP TABLE users").expect("statement after # newline");
    assert_eq!(after_hash_newline.target, "users");

    let after_mid_dash =
        check_sql_statement("SELECT 1; --\nDROP TABLE users").expect("statement after mid --");
    assert_eq!(after_mid_dash.target, "users");

    let after_block =
        check_sql_statement("/* comment */ DROP TABLE users").expect("statement after /* */");
    assert_eq!(after_block.target, "users");

    let star_select =
        check_sql_statement("SELECT * FROM t; DROP TABLE users").expect("select star before drop");
    assert_eq!(star_select.target, "users");

    let quoted_dashes =
        check_sql_statement("SELECT '--'; DROP TABLE users").expect("dashes inside quotes");
    assert_eq!(quoted_dashes.target, "users");

    let hyphen_ident =
        check_sql_statement("SELECT a-b; DROP TABLE users").expect("hyphen between idents");
    assert_eq!(hyphen_ident.target, "users");

    let minus_expr =
        check_sql_statement("SELECT 1 - 2; DROP TABLE users").expect("single minus operator");
    assert_eq!(minus_expr.target, "users");

    let qualified =
        check_sql_statement("DROP TABLE public.user_accounts").expect("qualified identifier");
    assert_eq!(qualified.target, "public.user_accounts");
}
