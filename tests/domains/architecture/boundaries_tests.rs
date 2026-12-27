use super::boundaries::{
    scan_core_violations, scan_infra_confinement, scan_infra_ses_outside_backends,
    scan_infra_violations, scan_ui_violations, BoundaryRule,
};
use super::boundary_matchers::strip_cfg_test_items;

#[test]
fn test_boundary_scanner_adversarial_matrix() {
    let grouped = "use std::{env, fs};\nuse tokio::{fs as tfs, process::Command};";
    let core_grouped = scan_core_violations(grouped);
    assert!(core_grouped.contains(&BoundaryRule::CoreStdFs));
    assert!(core_grouped.contains(&BoundaryRule::CoreTokioFs));
    assert!(core_grouped.contains(&BoundaryRule::CoreTokioProcess));

    let precision_neg =
        "use crate::{core::{ui}};\nuse crate::{core::ui};\nuse std::{env as fs};\nuse super::{submod::{ui}};\nuse super::{foo as ui};";
    assert!(scan_core_violations(precision_neg).is_empty());

    let precision_pos = "use crate::{core::{a, b}, ui};\nuse std::{io::Read, fs::File};";
    let core_pos = scan_core_violations(precision_pos);
    assert!(core_pos.contains(&BoundaryRule::CoreUiRef));
    assert!(core_pos.contains(&BoundaryRule::CoreStdFs));

    let super_escape = "use super::super::infra::db;\nuse super::ui::theme;";
    let core_super = scan_core_violations(super_escape);
    assert!(core_super.contains(&BoundaryRule::CoreInfraRef));
    assert!(core_super.contains(&BoundaryRule::CoreUiRef));

    assert!(scan_infra_violations("use crate::{core, ui};").contains(&BoundaryRule::InfraUiRef));
    assert!(scan_infra_violations("use super::ui::modal;").contains(&BoundaryRule::InfraUiRef));
    assert!(scan_infra_violations("let s = \"crate::ui\";").is_empty());

    let ignored_comments_and_raw = concat!(
        "// crate::ui\n",
        "/* /* std::fs crate::infra */ */\n",
        "let raw = r#\"crate::ui std::fs\"#;"
    );
    assert!(scan_core_violations(ignored_comments_and_raw).is_empty());
    assert!(scan_infra_violations(ignored_comments_and_raw).is_empty());

    let literal_only = "let s = \"std::fs rusqlite crate::infra libc\";";
    assert!(scan_core_violations(literal_only).is_empty());

    let ui_sample = "static CACHE: std::sync::LazyLock<std::sync::Mutex<Vec<u8>>> = std::sync::LazyLock::new(Default::default);\nlet (db, tr, p) = (\"opencode.db\", \"transcript.jsonl\", \"ses_\");";
    let ui_hits = scan_ui_violations(ui_sample);
    assert!(ui_hits.contains(&BoundaryRule::UiStaticMutexOrRwLock));
    assert!(ui_hits.contains(&BoundaryRule::UiHardcodedDbPath));
    assert!(ui_hits.contains(&BoundaryRule::UiHardcodedTranscriptPath));
    assert!(ui_hits.contains(&BoundaryRule::UiSesPrefixHeuristic));

    for ok_static in [
        "fn spawn<F: Send + 'static>(f: F) { let _m = std::sync::Mutex::new(0); }",
        "let r#static = Mutex::new(0);",
        "fn f(x: usize) { let _m = x as Mutex; }",
    ] {
        assert!(!scan_ui_violations(ok_static).contains(&BoundaryRule::UiStaticMutexOrRwLock));
    }
    assert!(scan_ui_violations("// opencode.db\n/* ses_ */").is_empty());
    assert!(scan_ui_violations("let s = r#\"opencode.db\"#;")
        .contains(&BoundaryRule::UiHardcodedDbPath));
    assert!(scan_core_violations("use super::").is_empty());
    assert!(scan_ui_violations("let s = \"ses_{}\";").contains(&BoundaryRule::UiSesPrefixHeuristic));
    assert!(scan_ui_violations("pub use crate::{infra::A, core::*};").is_empty());
    assert!(scan_ui_violations("pub use crate::infra::history::PromptHistory;").is_empty());

    for snippet in [
        "type InnerLock = std::sync::Mutex<Vec<u8>>;\ntype OuterLock = std::sync::Arc<InnerLock>;\nstatic ALIASED: std::sync::LazyLock<OuterLock> = std::sync::LazyLock::new(Default::default);",
        "use std::sync::RwLock as SyncRwLock;\nstatic RW: SyncRwLock<u8> = SyncRwLock::new(0);",
        "type A = ([u8; 1], std::sync::Mutex<u8>);\nstatic X: A = todo!();",
        "static X: ([u8; 1], std::sync::Mutex<u8>) = todo!();",
        "use std::sync::{Mutex as M};\nstatic X: M<u8> = M::new(0);",
        "static X: () = { let _ = 1; let _m: std::sync::Mutex<u8>; };",
        "type T<A: Fn() -> u8, B: Tr<X = u8>> = std::sync::Mutex<(A, B)>;\nstatic X: T<u8, u8> = todo!();",
        "type B<const N: usize = { (1 << 2) >> 1 }> = std::sync::Mutex<[u8; N]>;\nstatic X: B = todo!();",
        "type W<A> where [(); { let k = match 0 { _ => 1 }; k }]: Send = std::sync::Mutex<A>;\nstatic X: W<u8> = todo!();",
    ] {
        assert!(scan_ui_violations(snippet).contains(&BoundaryRule::UiStaticMutexOrRwLock));
    }

    for snippet in [
        "pub(crate) use crate::infra::*;",
        "pub use super::infra::*;",
        "pub(in crate::ui) use crate::infra::*;",
        "pub use crate::{core::A, infra::*};",
        "pub use crate::infra::history::*;",
    ] {
        assert!(scan_ui_violations(snippet).contains(&BoundaryRule::UiWildcardInfraReexport));
    }

    let core_storage =
        "let p = \"opencode.db\"; let t = \"antigravity-oauth-token\"; let l = \"transcript.jsonl\";";
    assert!(scan_core_violations(core_storage).contains(&BoundaryRule::CoreHardcodedStoragePath));
    assert!(scan_core_violations("let id = \"ses_123\";")
        .contains(&BoundaryRule::CoreSesPrefixHeuristic));

    assert!(scan_ui_violations("let b = BackendKind::OpenCode;")
        .contains(&BoundaryRule::UiBackendKindVariantBranch));
    assert!(scan_ui_violations("let b = BackendKind::Agy;")
        .contains(&BoundaryRule::UiBackendKindVariantBranch));
    assert!(
        scan_ui_violations("let b = BackendKind::parse(\"opencode\");")
            .contains(&BoundaryRule::UiBackendKindVariantBranch)
    );
    assert!(scan_ui_violations("let b = BackendKind::parse(\"agy\");")
        .contains(&BoundaryRule::UiBackendKindVariantBranch));
    assert!(
        scan_ui_violations("use crate::core::backend::BackendKind::{Agy, OpenCode};")
            .contains(&BoundaryRule::UiBackendKindVariantBranch)
    );
    assert!(
        scan_ui_violations("use crate::core::backend::BackendKind::*;")
            .contains(&BoundaryRule::UiBackendKindVariantBranch)
    );
    assert!(
        !scan_ui_violations("fn f() {}\n#[cfg(test)]\nmod t { let b = BackendKind::Agy; }")
            .contains(&BoundaryRule::UiBackendKindVariantBranch)
    );
    assert!(scan_ui_violations(
        "#[cfg(test)]\nmod t {\n    let b = BackendKind::Agy;\n}\nfn prod() { let x = BackendKind::OpenCode; }"
    )
    .contains(&BoundaryRule::UiBackendKindVariantBranch));

    assert!(scan_infra_ses_outside_backends(
        "src/infra/history/hydrate.rs",
        "let s = \"ses_\";"
    ));
    assert!(!scan_infra_ses_outside_backends(
        "src/infra/backends/opencode.rs",
        "let s = \"ses_\";"
    ));
    assert!(!scan_infra_ses_outside_backends(
        "src/infra/history/migrations.rs",
        "let s = \"ses_%\";"
    ));

    for marker in [
        "history.db",
        "conversation_summaries.db",
        "antigravity-oauth-token",
    ] {
        assert!(scan_ui_violations(&format!("let s = \"{}\";", marker))
            .contains(&BoundaryRule::UiHardcodedDbPath));
    }

    assert!(
        scan_core_violations("use crate::engine::AcpEngine;").contains(&BoundaryRule::CoreInfraRef)
    );
    assert!(scan_core_violations("use crate::transport::EngineConfig;")
        .contains(&BoundaryRule::CoreInfraRef));
    assert!(scan_core_violations("use crate::session::SessionManager;")
        .contains(&BoundaryRule::CoreInfraRef));

    assert!(scan_infra_confinement(
        "src/infra/transport/mod.rs",
        "fn f() { let _ = libc::SIGTERM; }"
    )
    .contains(&BoundaryRule::InfraLibcOutsideUnixProcess));
    assert!(scan_infra_confinement(
        "src/infra/process/unix.rs",
        "use std::os::unix::process::CommandExt; fn f() { let _ = libc::SIGTERM; }"
    )
    .is_empty());
    assert!(scan_infra_confinement(
        "src/infra/transport/mod.rs",
        "use std::os::unix::fs::PermissionsExt;"
    )
    .contains(&BoundaryRule::InfraOsUnixOutsideUnixProcess));
    assert!(scan_infra_confinement(
        "src/infra/transport/mod.rs",
        "use std::os::windows::process::CommandExt;"
    )
    .contains(&BoundaryRule::InfraOsWindowsOutsideWindowsProcess));
    assert!(scan_infra_confinement(
        "src/infra/process/windows.rs",
        "use std::os::windows::process::CommandExt;"
    )
    .is_empty());
    assert!(scan_infra_confinement(
        "src/infra/config_store.rs",
        "fn f() { let _ = std::env::var(\"HOME\"); }"
    )
    .contains(&BoundaryRule::DirectOsPathEnvOutsidePaths));
    assert!(scan_infra_confinement(
        "src/infra/paths.rs",
        "fn f() { let _ = std::env::var(\"HOME\"); }"
    )
    .is_empty());

    let unbalanced_cfg_test =
        "#[cfg(test)]\nmod t {\n    fn s() { let _ = \"{\"; let _ = '{'; }\n}\nfn prod() { let _ = libc::SIGTERM; }\n";
    let stripped = strip_cfg_test_items(unbalanced_cfg_test);
    assert!(stripped.contains("fn prod()"));
    assert!(
        scan_infra_confinement("src/infra/transport/mod.rs", unbalanced_cfg_test)
            .contains(&BoundaryRule::InfraLibcOutsideUnixProcess)
    );

    let cfg_all_test =
        "#[cfg(all(test, unix))]\nmod t { fn x() { let _ = libc::SIGTERM; } }\nfn ok() {}\n";
    assert!(scan_infra_confinement("src/infra/transport/mod.rs", cfg_all_test).is_empty());
}
