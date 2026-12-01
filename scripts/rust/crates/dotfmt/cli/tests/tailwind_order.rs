#![forbid(unsafe_code)]

mod common;

use common::dotfmt;
use std::fs;

const SOURCE: &str = "export const A=()=> <div className=\"p-4 flex m-2 text-sm\"/>;\n";

fn project(order: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("project directory");
    fs::write(
        root.path().join("package.json"),
        "{\"name\":\"noproj\",\"private\":true}\n",
    )
    .expect("package.json");
    fs::write(
        root.path().join("dotfmt.dotfile"),
        format!(
            "typescript {{\n tailwind = on\n tailwind_order = {order}\n type_aware = false\n}}\n"
        ),
    )
    .expect("dotfmt.dotfile");
    fs::create_dir_all(root.path().join("src")).expect("src");
    fs::write(root.path().join("src/a.tsx"), SOURCE).expect("source");
    root
}

#[test]
fn project_order_without_a_local_tailwind_is_a_configuration_error() {
    let root = project("project");
    let output = dotfmt(root.path())
        .args(["--stdin", "src/a.tsx"])
        .stdin(SOURCE)
        .run();
    assert_eq!(output.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(output.stderr.contains("tailwind order:"), "{output:?}");
    assert!(
        output
            .stderr
            .contains("no Tailwind stylesheet or config found"),
        "{output:?}"
    );
}

#[test]
fn auto_order_uses_the_builtin_native_order_without_a_local_tailwind() {
    let root = project("auto");
    let output = dotfmt(root.path())
        .args(["--stdin", "src/a.tsx"])
        .stdin(SOURCE)
        .run();
    assert!(output.success(), "{output:?}");
    assert!(
        !output.stderr.contains("using the Rust order"),
        "the native path has no Node fallback warning: {output:?}"
    );
    assert!(
        output.stdout.contains("className=\"m-2 flex p-4 text-sm\""),
        "{output:?}"
    );
}

#[test]
fn sibling_package_stylesheet_warns_only_with_verbose() {
    let root = tempfile::tempdir().expect("monorepo");
    let root_path = root.path();
    fs::write(
        root_path.join("pnpm-workspace.yaml"),
        "packages:\n  - packages/*\n",
    )
    .expect("workspace");
    fs::write(
        root_path.join("package.json"),
        "{\"name\":\"root\",\"devDependencies\":{\"tailwindcss\":\"^4.0.0\"}}\n",
    )
    .expect("root package");
    fs::write(
        root_path.join("dotfmt.dotfile"),
        "css {\n  tailwind = on\n}\n",
    )
    .expect("config");
    let ui = root_path.join("packages/ui/src");
    fs::create_dir_all(&ui).expect("ui");
    fs::write(
        root_path.join("packages/ui/package.json"),
        "{\"name\":\"@repo/ui\",\"devDependencies\":{\"tailwindcss\":\"^4.0.0\"}}\n",
    )
    .expect("ui package");
    fs::write(ui.join("globals.css"), "@import \"tailwindcss\";\n").expect("ui stylesheet");
    let web = root_path.join("packages/web/src");
    fs::create_dir_all(&web).expect("web");
    fs::write(
        root_path.join("packages/web/package.json"),
        "{\"name\":\"web\"}\n",
    )
    .expect("web package");
    let entry = web.join("index.css");
    let content = "@import \"@repo/ui/src/globals.css\";\n.a{color:red}\n";
    fs::write(&entry, content).expect("web entry");

    let quiet = dotfmt(root_path).args(["packages/web/src/index.css"]).run();
    assert!(quiet.success(), "{quiet:?}");
    assert!(
        !quiet.stderr.contains("outside the source package"),
        "discovery warnings must be quiet by default: {quiet:?}"
    );

    fs::write(&entry, content).expect("reset");
    let verbose = dotfmt(root_path)
        .args(["--verbose", "packages/web/src/index.css"])
        .run();
    assert!(verbose.success(), "{verbose:?}");
    assert!(
        verbose.stderr.contains("outside the source package"),
        "the sibling stylesheet must be reported under --verbose: {verbose:?}"
    );
}
